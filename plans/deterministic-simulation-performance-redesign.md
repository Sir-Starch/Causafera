# Deterministic Simulation Performance and Reconstructable History

**Status:** Completed on 2026-12-30 (P0 to P11; see "Close-out" at the end for what was not built and not run). Accepted for staged execution on 2026-11-15.
**Date:** 2026-10-24.
**Baseline:** `e0a35b9` on `main`; simulation/storage changes from PR #41 merged as
`e1a2feb455765a189bb799dc2fc6b6d00efebabd`.
**Execution authority:** The maintainer requested “Execute the pending plan” on 2026-11-15.
This authorizes staged implementation and the required local checkpoint commits. The original
2026-10-24 task permitted research and planning only; that restriction describes the research
record below. P1 must still explicitly settle and document contract changes after P0 passes;
no production format or runtime default changes during P0.
**Primary work:** `TODO-PERF-004`; related measurement work: `TODO-PERF-003`.

## Goal

Make authoritative simulation cost follow the physical and cognitive work performed, rather than
the number of diagnostic graph objects created or the age of a world. Preserve exact deterministic
continuation, physical conservation, reconstructable past state, and inspectable causal and
epistemic ancestry. Historical inspection may spend computation to reconstruct detail. Normal
simulation must not construct and persist that detail merely so it can be inspected later.

The chosen architecture is a **deterministic transition engine with a compact input/commit journal,
immutable paged continuation checkpoints, and verified replay that materializes causal evidence on
demand**. A bounded optional evidence cache accelerates repeated inspection. Full eager tracing
remains a diagnostic oracle, not the production persistence model.

This is a replacement of the event-as-storage architecture, not a promise to make millions of
SQLite row operations inexpensive. It also replaces history-wide startup verification, receipt-sized
checkpoints, and graph-dependent execution. Dense numerical kernels and deterministic parallel work
follow the separation. Approximate physics, GPU execution, and distributed simulation are not
prerequisites for the replacement.

Performance numbers in the acceptance tables are **engineering requirements**, not measurements or
predicted speedups. If a gate fails, the work remains incomplete; do not lower it silently.

## Context

### Evidence and its limits

The author of this proposal inspected current source, tests, the local merged PR diff and commit
history, GitHub PR metadata/discussion, accepted decisions, checked-in benchmark descriptions,
retained machine-readable reports, and the original saved 100-tick bundle. The initial worktree was
clean. GitHub returned no discussion comments for [PR #41](https://github.com/Sir-Starch/Causafera/pull/41).
The PR changed 118 files, adding 35,057 and deleting 1,630 lines. Its scope was structural storage,
recovery, exact replay, and historical Explanation, not acceptable wet-world throughput.

The original report is
`.omo/evidence/causal-history-storage/task-11-hydrology-100.ndjson`, SHA-256
`df82f8293ba381b96f35ffe89a43bbb687ab4adb56a20188619caf2f9fbb7928`.
That checksum was recomputed during this investigation. The adjacent manifest identifies matching
implementation `db2bfc2057c66dc150286016a2cca4cff173d22a`; the exact working-tree SHA of the original
execution was not captured. Do not relabel it as a fresh run at this proposal's baseline.

| Original production-path workload | Recorded result |
| --- | ---: |
| Seed / surface grid / active layout | 20260731 / 9,216 hydrology cells / nine area chunks |
| Promoted actors / bootstrap population | 0 / 0, confirmed from `config()` and `RuntimeConfig::new` |
| Physics | Conductive wet hydrology with explicit forcing at tick 3; thermal, mana, terrain and resolution systems also run |
| Build / CPU | Release, Rust 1.97.1, Ryzen 9 7950X3D, 32 logical CPUs |
| 100 tick calls | 531.942497 s |
| Explicit save | 10.631516 s |
| Saved-bundle reopen | 567.273923 s |
| Recovery replay / reported lost ticks | 0 / 0 |
| Final bounded snapshot | 35,221,300 bytes; no full-history section `0x000A` |
| Hot causal history | 4,194,192 / 4,194,304 bytes |
| Conservation | 100 checked zero residuals |
| Equality | Physical, history and experiment digests equal after reopening |

The loop timings per ten ticks range from 45.79 to 62.75 seconds. This is not a per-tick
distribution and is not a CPU profile. In particular, **567 seconds of reopening did not consist of
replaying 100 ticks**: the report explicitly says zero replayed ticks.

The world is empty of residents, not empty of other physics. Neither old one-chunk numbers nor the
pre-PR 15-tick export-limited run is a controlled before/after comparison with this 100-tick run.
There is no justified attribution of a percentage of total tick time to the solver, SQLite, hashing,
allocations, fsync, checkpoints, or summaries yet.

### New bounded, read-only observations

The retained bundle is
`target/causafera-hydrology-history-1000-1587034-0`. Its name does **not** mean 1,000 ticks were run.
Inspection used Python's SQLite connection with `mode=ro&immutable=1` after confirming its WAL was
empty. No production open, recovery, index rebuild, or mutation was invoked. The connection used a
15-second progress-handler limit. Counts completed; a subsequent all-evidence-schema grouping was
interrupted at the limit and produced no result. SQL timings from this inspection are not runtime
benchmarks. `immutable=1` must not be used against a live writer or a non-empty WAL.

| Artifact / logical table | Exact observed size or count |
| --- | ---: |
| `catalog.sqlite` | 4,816,711,680 bytes; 1,175,955 pages of 4,096 bytes; zero freelist pages |
| Segment files | 51 files; 2,764,230,194 bytes |
| Checkpoint files | 29 files; 1,290,099,909 bytes |
| Snapshot files | 2 files; 38,853,995 bytes |
| Frames | 101; 12,468,343 records; largest frame 169,821 records |
| Durable catalog generations | 52 including genesis; highest generation 101 |
| Events | 7,431,871 |
| Evidence | 5,036,472 |
| Cause edges | 16,630,509 |
| Effect edges | 8,112,664 |
| Evidence anchors | 9,325,415 |

Thus the five large tables contain **46,536,931 rows**, before their secondary indexes. The
34,068,588 relationship/effect/anchor rows are additional to the 12,468,343 canonical records. The
catalog is larger than the canonical segments. That is direct write/storage amplification, not an
inference from elapsed time. The file sizes exclude shared-memory bookkeeping and filesystem
compression/reflink effects; they are logical file bytes, not device traffic.

Three frames were also inspected by their length delimiters and numeric schema/kind fields. This
was a framing/count inspection, **not** an independent BLAKE3 integrity audit. The first frame is
bootstrap; physical ticks 1, 10 and 100 are frame ordinals 1, 10 and 100. Catalog generation is a
group-publication identity and must not be confused with tick or frame ordinal.

| Frame's physical tick | All records | Encoded bytes | Causal events | Coarse-input leaves / input aggregate nodes / process nodes |
| --- | ---: | ---: | ---: | --- |
| 1 | 169,821 | 45,114,145 | 41,538 | 0 / 0 / 0 |
| 10 | 160,591 | 36,413,070 | 88,934 | 18,432 / 18,412 / 18,412 |
| 100 | 99,124 | 21,300,364 | 66,802 | 18,432 / 18,412 / 18,412 |

At tick 100 those three coarse families alone contribute 55,256 events and 9,679,168 encoded
record bytes, excluding SQL amplification. That is about 82.7% of causal events and 45.4% of that
frame's bytes. Another 1,729 terminal aggregation events occupy 498,645 bytes. Hydrology transfer
evidence has 20,329 records / 6,873,597 bytes, and storage evidence has 11,721 records / 2,095,877
bytes. These are measured representation costs, not measured CPU shares.

The small reduction from 18,432 member leaves to 18,412 process invocations across two vertical
passes demonstrates almost-singleton exact constitutive grouping in this sampled world. It does
not prove every group is singleton or that changing resolution preserves the trajectory.

### Established mechanisms versus unmeasured hypotheses

| Finding | Source and consequence | What remains unmeasured |
| --- | --- | --- |
| Detailed evidence is produced eagerly and declared `ReplayRequired` | `runtime/src/hydrology.rs::hydrology_tick_evidence` constructs one record per change/transfer, serializes carrier addresses and proposal keys, hashes payloads, sorts records and archives them | Its fraction of wall time and allocation traffic |
| Solver arithmetic and diagnostic construction are entangled | `domains/src/hydrology/evolution.rs` carries event keys, references, receipts, terminal leaves and coarse members alongside water arithmetic; runtime builds a second mapped DAG | Cost of arithmetic alone with identical semantics |
| Coarse provenance adds near-per-cell scaffolding | `runtime/src/hydrology_events.rs::build_hydrology_batch` emits member leaves, input trees, process events, terminal tree and a conservation event; even evaluated zero groups remain nodes | Contribution to CPU time; homogeneous versus heterogeneous crossover |
| Exact grouping can fail to reduce work | `domains/src/hydrology/resolution.rs::HydrologyConstitutiveKey` includes complete substrate, metric and boundary identity; terrain-dependent coefficients differ | Numerical benefit of alternative discretizations; none is assumed |
| Persistence normalizes every event/evidence relation into SQL | `persistence/src/history_store.rs::insert_indexes` executes prepared statements for records and each cause/effect/anchor | Transaction, index maintenance, syscall and device-time breakdown |
| Open performs historical verification and digest reconstruction repeatedly | `HistoryStore::open_with_registry_and_hooks`: sealed segments, checkpoints, `rebuild_indexes_if_incomplete`, then `for_each_record`; expected counts and index comparison each decode history | Exact pass count and per-stage elapsed time in this workload |
| A fresh indexed reader also validates all historical indexes | `history_store_reader.rs::new_indexed` calls `validate_catalog_indexes`; that decodes frames and calls `validate_indexed_frame` with multiple SQL queries per record | Which reader construction paths repeat this during a full open |
| A single cold item is coupled to a large decoded frame | `indexed_frame` / bounded frame cache; current format makes a whole tick one frame | Cache misses, decoded bytes per query and dependency checks during ticks |
| Tick boundary repeats work over retained history | `tick_transaction.rs::validate_completed_tick` validates hydrology, including all retained batches, then encodes the complete hydrology section solely to measure its size | Time spent rechecking unchanged receipts and re-encoding them |
| Byte-triggered checkpoints amplify evidence volume | Default 64 MiB of frames or 4,096 ticks triggers a full bounded snapshot; actual 100-tick bundle has 29 checkpoint files | Checkpoint latency distribution and fraction inside tick timings |
| Every public `tick()` also constructs a runtime snapshot | `runtime.rs::tick`, `run_ticks`, `RuntimeState::snapshot`; physical digest is computed from current state for summaries | Cost relative to physics, including expensive observer projections |
| Trace bookkeeping participates in execution | Mana's source-descendant selection traverses `CausalTraceStore`; pattern samples, resolution signals, last-change fields and actor ancestry carry trace IDs | Which references only select ancestry and which comparisons/orderings affect numeric outcomes |
| Current scalability is capped structurally | Radius <= 4, one tick/one bounded frame, monolithic 192 MiB hydrology section / 256 MiB envelope and 128 MiB checkpoint bounds | Performance after removing these structural caps |

The synthetic `history-scale` benchmark appends one causal record per measured tick. It showed
bounded append CPU versus history age, but neither stresses 100,000-record ticks nor proves fast
opening; its own million-record reopen took 13.763 seconds. It cannot validate this replacement.

### Source and direct-test map

Paths in the mechanism table abbreviate `crates/causafera-<owner>/src/`. The concrete starting points
below let an executor navigate without repeating the repository-wide investigation:

| Responsibility | Current source | Direct existing test/evidence starting points |
| --- | --- | --- |
| Scheduler, phase order, RNG | `crates/causafera-core/src/{scheduler,phases,random}.rs` | Core unit tests; `crates/causafera-runtime/tests/hydrology_legacy_compatibility.rs` |
| DAG identity/validation and cold ancestry | `crates/causafera-core/src/provenance.rs`, `crates/causafera-core/src/causal_history/` | `crates/causafera-core/tests/causal_history_provenance.rs` |
| Runtime publication, undo and summaries | `crates/causafera-runtime/src/{runtime,tick_transaction,tick_undo,history_transaction}.rs` | Tick transaction unit tests; `crates/causafera-runtime/tests/bundle_lifecycle.rs` |
| Water state and immutable coefficients | `crates/causafera-geography/src/hydrology/{state,substrate,metric,forcing}.rs` | Geography tests and runtime `hydrology_import_validation` target |
| Water arithmetic, grouping and receipts | `crates/causafera-domains/src/hydrology/{evolution,resolution,proposal,receipts}.rs` | Domain hydrology unit tests; runtime `hydrology_determinism` and `hydrology_runtime` targets |
| Water event/evidence and import adapters | `crates/causafera-runtime/src/{hydrology,hydrology_events,hydrology_validation,hydrology_undo}.rs` | Runtime `hydrology_history_evidence`, `hydrology_explanation`, `hydrology_persistence` targets |
| Cross-domain continuation/origins | `crates/causafera-runtime/src/{mana,thermal,pattern_history,resolution,material_surface,bootstrap,population}.rs`, `crates/causafera-runtime/src/actors/` | `material_surface_loop`, `thermal_determinism`, `thermal_conservation_aggregates`, `observer_boundary` targets |
| Current digest/recipe inventory | `crates/causafera-runtime/src/{digest_inventory,digests,recipe_identity}.rs`, digest methods in `runtime.rs` | `digest_schema_9`, `causal_history_baseline` targets and inventory unit tests |
| Storage/open/read amplification | `crates/causafera-persistence/src/{history_store,history_store_reader,history_format,checkpoint,checkpoint_trigger}.rs` | Persistence `history_store`, `checkpoint`, `history_format` targets |
| Bundle/current checkpoint restore | `crates/causafera-runtime/src/{bundle,bounded_snapshot,snapshot_sections,legacy_migration}.rs` | `bundle_lifecycle`, `snapshot_sections_history_anchor`, `causal_history_migration` targets |
| Historical claims / observer delivery | `crates/causafera-runtime/src/{history_reader,hydrology_history_explanation,hydrology_projection}.rs`, `crates/causafera-explanation/src/ir.rs`, `apps/observer/src-tauri/src/session.rs` | Runtime historical Explanation tests; observer session/protocol tests |
| Representative versus synthetic benchmarks | `apps/observer/src-tauri/examples/hydrology_bench.rs`, `crates/causafera-runtime/examples/performance_baseline/history_scale.rs` | Archived NDJSON, `docs/performance/benchmarks.md` |

This map names test targets, not commands already executed in this planning task. Sources/tests
are the implementation baseline; no generated index or prior agent summary was treated as authority.

The old benchmark paragraph asserting “the causal trace store, not the solver” from run-length
timings is a hypothesis, not a component profile. The stronger evidence above establishes costly
mechanisms, but this plan does not repeat that attribution as proven.

## Relevant invariants

Retain the goals of INV-001–013, INV-015–025, INV-027–043: explicit causality, physically grounded
agents and mana, phase-controlled mutation, replay, honest evidence, spatial coherence, versioning,
modularity and measurement. INV-017 and INV-018 are reasons to replace an inefficient representation,
not reasons to retain it. No cognition gets an objective trace address.

The accepted execution scope permits reconsidering architectural means at the P1 gate. The following changes must be
accepted and documented in stage P1 before implementation becomes production guidance:

| Current contract | Replacement contract |
| --- | --- |
| INV-014's stored provenance, read alongside TRACE/PERSIST as an eagerly persisted DAG | Stored genesis/continuation checkpoints, complete applied inputs, executor identity and verified commitments must uniquely determine all significant transitions and their causal witnesses. Exact replay is stored provenance; narrative reconstruction is never evidence. |
| INV-019 emergence inspectability | Preserve full historical inspectability, but distinguish reconstructable history from already materialized evidence; budgeted asynchronous replay is allowed. |
| INV-026 references to supporting traces | Accept scoped, stable event addresses and verified materialized witnesses. A hash alone cannot support a numeric or causal claim. |
| RFC-TRACE-001 sequential event IDs and physically appended edges | V9 keeps its identities; V10 uses stable transition addresses and virtual causal relations independent of tracing mode. |
| RFC-PERSIST-002 every event/evidence record canonical and all reachable bytes checked on open | V9 stays readable. V10 journals inputs/commitments, stores paged continuation checkpoints, verifies consumed objects before use and offers an explicit complete archive scrub. |
| RFC-HYDRO-001 / hydrology plan mandatory 16-ary causal scaffolding and receipt retention | Preserve equations, substage order, per-process allocations, limiters and exact water accounting; generate fine witnesses and aggregate views during replay rather than as physical state. |
| TODO-PERF-004 preserving every canonical V9 record/digest as the optimization criterion | Preserve physical/continuation behavior and causal information; intentionally version representation, identifiers, history digest and evidence schemas. |

Execution of this plan does not silently supersede those sources. Its accepted version must link a new
`docs/rfc/RFC-PERSIST-003.md` and `docs/adr/ADR-007.md`, with explicit supersession scopes in the old
RFCs. Existing archives and their claimed identities do not change. Tests asserting old identities
continue on the legacy executor; they are not rewritten to bless different V9 bytes.

## Ontology domains affected

Execution, persistence, provenance, Explanation and observer interfaces are the main surfaces.
Hydrology is the critical acceptance workload, with thermal, terrain, mana, resolution,
actor/material contact, perception, cognition and population required for the cross-domain proof.
This work implements no new ecosystems, civilizations, history synthesis, mana schools, occupations,
language vocabulary, or human semantic categories. It does not promote current domain maturity.

## Causal carriers affected

Water cell/bucket/face/edge transfers; external forcing; energy reservoirs and thermal exchange;
standing terrain and temporal physical patterns; mana diffusion and material gates; resolution
signals; objective actor actions; physical sensory acquisition and subjective interpretation;
bootstrap dependencies and creation/deletion identities. The carrier remains simulated state. Its
diagnostic receipt becomes replay output unless the inventory proves it affects future execution.

Persistent autobiographical memory, learned beliefs and documents are **not** disposable diagnostic
history. Any part consumed by later agents remains authoritative continuation data, even if cold.
INV-032 does not permit replacing memory accessible to agents with observer-only trace replay.

## Relevant documents

Repository sources read for this investigation and authoritative links for executors:

- [Plan structure and index](../PLANS.md), [agent workflow](../AGENTS.md),
  [contribution/validation rules](../CONTRIBUTING.md).
- [Thesis](../docs/vision/project-thesis.md), [distinctive goals](../docs/vision/uniqueness.md),
  [invariants](../docs/architecture/invariants.md),
  [development rebaseline](../docs/architecture/detailed-development-rebaseline.md).
- [Determinism](../docs/architecture/determinism.md),
  [provenance](../docs/architecture/provenance.md),
  [performance architecture](../docs/architecture/performance.md),
  [benchmark evidence](../docs/performance/benchmarks.md),
  [performance philosophy](../docs/performance/philosophy.md),
  [metrics](../docs/performance/metrics.md).
- [TRACE-001](../docs/rfc/RFC-TRACE-001.md), [PERSIST-001](../docs/rfc/RFC-PERSIST-001.md),
  [PERSIST-002](../docs/rfc/RFC-PERSIST-002.md), [HYDRO-001](../docs/rfc/RFC-HYDRO-001.md),
  [RES-001](../docs/rfc/RFC-RES-001.md), [EXPLAIN-001](../docs/rfc/RFC-EXPLAIN-001.md).
- [ADRs 001–006](../docs/adr/ADR-001.md): Rust, modular crates, RNG streams, headless observer,
  desktop stack, versioned protocol. None mandates eager event persistence or a global runtime lock.
- [Completed storage plan](causal-history-storage.md), [hydrology plan](hydrology.md),
  [earlier performance investigation](performance-baseline-and-digest-cost.md),
  [bootstrap closure](production-bootstrap-receipt-closure.md).
- [Hydrology implementation description](../docs/world/hydrology.md),
  [Explanation architecture](../docs/explanation/architecture.md),
  [carriers](../docs/ontology/causal-carriers.md),
  [backlog](../docs/development/todo-backlog.md), [roadmap](../docs/roadmap/roadmap.md),
  [maturity matrix](../docs/ontology/domain-coverage-matrix.md).

External primary sources inform mechanisms, not Causafera performance claims:

- [rr engineering report](https://arxiv.org/abs/1705.05937): practical record/replay makes the
  nondeterministic boundary explicit. Causafera should replay its simulation semantics, not record
  operating-system scheduling with rr. The report supplies no speedup estimate for this engine.
- [SQLite WAL](https://sqlite.org/wal.html) and
  [synchronous semantics](https://sqlite.org/pragma.html#pragma_synchronous): retain FULL durability
  for authoritative catalog commits; lowering fsync guarantees is not an optimization substitute.
- [rand's RNG documentation](https://docs.rs/rand/latest/rand/rngs/struct.StdRng.html): `StdRng`
  does not promise a stable algorithm across dependency upgrades. Local lockfile currently pins
  `rand 0.8.7`, `rand_chacha 0.3.1`; local `core/src/random.rs` uses `StdRng`. Preserve the historical
  generator and sampling implementation explicitly, with golden vectors.
- [AMReX coarse/fine flux documentation](https://amrex-codes.github.io/amrex/docs_html/AmrCore.html):
  conservative adaptive grids need interface-flux reconciliation. This illustrates why a future
  genuine coarse solver cannot be introduced just by deleting fine cells or changing a level flag.

## Current state

### Existing contracts that remain useful

Keep typed fixed-point arithmetic and checked overflow, frozen substage reads, canonical donor then
receiver allocation, whole-tick rollback, explicit topology/metrics, causal bootstrap, fail-closed
decoders, generation-pinned readers, honest missing-evidence states, and the existing negative and
corruption tests. The hot-window/cold-history distinction and bundle lifecycle introduced in PR #41
are useful concepts. Their present record representation and validation strategy are replaceable.

### Important traps

1. Removing disk writes alone leaves proposal keys, DAG sorting, fingerprints, receipts, clones and
   cold ancestry lookups on the numerical path. Merely adding `NoPersistence` will not meet the goal.
2. Removing graph objects without replacing last-change/reference state can alter future behavior,
   RNG consumption, sample ordering or resume. Current `digest_inventory.rs` is a digest inventory,
   not proof of a complete Markov/continuation state. For example, configuration and some pending
   fields are `NotDigested` yet require explicit persistence/derivation reasoning.
3. A final checkpoint and a seed cannot recover earlier states if inputs or the historical executor
   are unavailable. End-state equality alone does not prove the same intermediate causal witnesses.
4. A new history digest cannot equal the V9 fold of every detailed record without calculating those
   records. Version that contract deliberately instead of pretending it is an implementation detail.
5. Checking an archive completely requires reading it completely. Constant-age startup and immediate
   detection of every corrupted ancient byte are incompatible guarantees. Separate startup validity
   from archive audit and expose both states.
6. Full dynamic physics over N heterogeneous cells still needs at least linear work/data access.
   Replay storage does not make a million active cells free. Exact sparse activation cannot skip
   nonzero diffusion, forcing, periodic samples or cross-domain effects.
7. Current coarse hydrology omits internal block faces and may alter trajectories by design. A
   singleton group fast path must retain that face selection; replacing the whole coarse step with
   a fine step is not an exact optimization.
8. Group durability's 250 ms is currently checked at append boundaries, not a preemptive deadline.
   A multi-second tick or stalled writer can exceed it. Preserve the actual acknowledged frontier;
   do not claim a hard power-loss time bound without a functioning timed writer and a measured bound.
9. Determinism is established on tested executors/targets, not from “Rust + seed” alone. Floating
   feature extraction and reductions, stable identities, compiler options, dependency revisions and
   random distribution algorithms need an execution compatibility contract.

## Proposed architecture

### A. Define exactly what determines the future

Let `C_t` be complete authoritative continuation state at the end of tick `t`, `I_(t+1)` the ordered
applied external inputs for the next tick, and `E` the immutable execution recipe:

```text
C_(t+1) = F_E(C_t, I_(t+1))
W_(t+1,Q) = Audit_E(C_t, I_(t+1), Q)
```

`W` contains requested causal witnesses for query scope `Q`. It is obtained by executing the same
numerical transitions with a read-only audit tap. It cannot modify `F`, select resolution, consume
additional simulation RNG, change tie breaks, or publish into the live world. A second hand-written
“explanation simulator” is prohibited.

```text
recipe + complete accepted inputs + prior continuation
                    |
           deterministic numeric kernel
                    |
         validated next continuation + compact commit
                    |                       |
              checkpoint pages       durable input/commit journal
                    \_______________________/
                                |
                    isolated verified replay
                                |
                 selected typed causal witnesses
                                |
                     Explanation -> observer
```

`C` includes numeric physical fields, authoritative subjective state/memory, pending next-tick work,
all stable object/counter identities, resolution and hysteresis, causal origins required for
continuation, forcing application markers, pattern windows, phase/time state and deterministic
random counters where applicable. `E` includes complete validated config and bootstrap recipe,
system/phase ordering, kernel/ruleset revisions, numeric/rounding rules, RNG and sampling versions,
required data packs and execution-target compatibility. `I` includes accepted intervention payloads,
applied tick, producer identity, sequence and validation result affecting state. A queued future
input must survive recovery once its acceptance has been acknowledged, even before it is applied.

Every field in `RuntimeState`, domain state, each `System` object and scheduler receives exactly one
classification in a checked machine-readable inventory:

| Class | Rule |
| --- | --- |
| Continuation | Persist in a versioned page/manifest section and include in continuation identity |
| Recipe | Persist once by immutable recipe reference; never default absent data on load |
| Applied/accepted input | Persist in the input journal with ordering and acknowledgment boundary |
| Derived execution cache | Pure rebuild rule, declared dependencies/invalidation epochs, empty-cache equivalence test |
| Scratch | No live value at a completed tick, or explicitly reset/derived before consumption |
| Derived evidence/read model | Reconstruct from `C`, `I`, `E`; excluded from continuation identity |
| Telemetry | No execution reader; reset/ignore on resume, excluded from identities |

Unknown classification is an error. New fields require inventory and tests. Clearing a cache must
not clear persistent autobiographical memory, pending proposals, input deduplication markers or
execution counters. Snapshot tests must advance after loading, not merely compare a displayed hash.

### B. Separate transitions, causal addresses and evidence

Keep proposal/reduce/commit for authoritative mutation. Replace “commit means allocate DAG objects”
with “commit validates and atomically installs deterministic domain deltas and a compact commit
descriptor.” Normal numerical code writes last-change addresses for changed properties; it does
not allocate parents/effects arrays, hash per-transition before/after values or persist witnesses.

New V10 event identity is a stable address, scoped by immutable history lineage. Use this fixed
32-byte logical address, encoded field-by-field, not by Rust memory layout:

```text
EventAddressV1:
    completed_tick: u64
    stable_producer_id: u32
    operation_schema_id: u32
    stable_subject_id: u64
    operation_ordinal: u32
    substage: u16
    reserved: u16 = 0
```

Producer registration declares its phase. The canonical causal order is
`(tick, phase_execution_rank, producer_execution_rank, substage, operation_rank, ordinal, subject)`;
numeric schema discriminants are not assumed to equal phase execution order. `operation_ordinal`
is a deterministic semantic iteration ordinal, never worker scheduling order. The registry gives
each operation its microstage rank, including demand, donor reduction, receiver reduction and
storage settlement; within a frozen independent microstage the ordinal is the canonical face/cell
iteration index. A local event's parents must precede it in this declared order. A genuinely
irregular local DAG uses a separate registered operation whose ordinal is the stable Kahn order;
this does not impose a DAG sort on the grid kernels. Overflow, duplicate addresses and future
parents reject the tick. Do not impose an ordering that silently reverses an existing physical
substage dependency.

Subjects use domain-owned collision-free registries, not truncated hashes of coordinates. Existing
chart-qualified carrier keys map to stable subject IDs at causal bootstrap in canonical order;
later creation allocates from persisted checked counters without renumbering existing subjects.
Dense grid subjects may use a validated stable region-base plus local ordinal. Field page layout,
tile scheduling and thread count cannot change a subject. Input object creation is deterministically
ordered before ID allocation. Schema/producer registries disambiguate typed subject namespaces.

A stored `CausalRef` is either a current address or a tagged legacy-prefix reference. Namespace and
branch are supplied by the pinned reader; cross-lineage references explicitly carry a lineage
reference. Budget the actual Rust enum size in memory tests; do not assume the 32-byte wire address
is the enum's resident size. Queries use `(lineage, EventAddress)` rather than a process-local ID.

Branching shares the immutable prefix up to a fork tick. References at/before the fork resolve
through that parent prefix; later references resolve in the child. A query/cache key always includes
the lineage, executor and fork root, so identical numeric addresses in divergent branches cannot
alias. Cross-world transfer uses an explicit source-lineage reference.

Detailed `TraceNode` and typed receipt payloads are generated during audited replay. They include
actual before/after values, ordered direct causes, decisions and limiter evidence. Fingerprints are
calculated there, using versioned canonical typed values. Aggregate dependencies can be canonical
range/set expressions over a tick/operator/partition, expanded on demand with pagination. A
16-ary tree need not be simulated just to fit a sixteen-parent event limit. A query that expands only
64 supporting nodes reports the remainder, rather than claiming a complete ancestry walk.

The address exists even if the witness is not materialized. An evaluated zero/rejected operation can
be requested by its operation/subject/time and reconstructed, but does not update a physical
last-change field when no property changed. Distinguish *last change*, *last evaluation*, and
*last external origin*; conflating them would break negative controls and limiter explanations.

Execution may not traverse the historical evidence store. Replace the mana source-descendant
selection with continuation-owned origin propagation through the actual transition dependencies;
persist exactly the ancestry facts used by execution, not a transitive diagnostic graph. Preserve
pattern counts, recurrence windows and resolution inputs as typed continuation state. Audit every
`traces.event`, ancestor/descendant test, latest-matching lookup, trace sort/dedup and ID comparison
at execution call sites. Explanation-only uses move downstream. Any call influencing arithmetic or
choice must have an explicit equivalent typed continuation rule and differential test before it is
removed. Replacing a failed history read with false/empty is prohibited.

On the fast path, typed continuation origins come only from validated imported state, accepted
input certificates or committed local transitions. Validate their temporal/namespace/rule bounds
without fetching historical witnesses. External callers cannot inject arbitrary unchecked event
addresses as physical causes. Ingestion verifies a historical-origin certificate outside the
numeric tick when such an input is supported. FullAudit and replay validate the expanded dependency
graph; a production transition does not rebuild it merely to prove an internally constructed
reference exists. Imported-state validation and the inventory-defined origin invariants are what
make that omission safe.

### C. One numerical implementation, multiple audit taps

Domain kernels accept immutable typed inputs and write numeric deltas into reusable buffers. A
generic tap receives immutable transition inputs and results. Production uses monomorphized
`NoAudit`; tests use `FullAudit`; a replay query uses `SelectedAudit`. Taps own only their output
buffers. No tap can borrow a mutable world, scheduler, simulation RNG, input queue or checkpoint
writer. Gate selection cannot affect which numerical branches are evaluated.

Hydrology must stop constructing `HydrologyEventPlan`, per-event `Vec` keys/causes, receipts and
coarse-member witness vectors in `NoAudit`. It still computes every requested/accepted amount
needed for the real allocation, checks capacities and exact totals, and retains rejection values
long enough for a selected tap. `FlowDecision` is stack data or a bounded face/work array, not a
permanent history object. Before/after scalar states can be passed to a tap without copying a
world. Coarse allocation arithmetic, including all current rounding and face suppression, stays
identical during the exact replacement.

Apply the same boundary to thermal, mana, material surfaces, bootstrap, resolution and actors. For
small non-grid domains, an owned domain delta is acceptable initially; the constraint is no eager
historical serialization or graph dependency in ordinary execution. Existing pure cognitive
subsystems need changes only at provenance/persistence adapters.

Conservation is checked online, before commit. Per-domain/per-partition totals and explicit boundary
exchange totals are compact audit obligations; they are not deferred to an observer query. Audited
replay additionally checks individual transfers and reconstructs all required typed receipts. A
zero global residual is necessary but insufficient: per-bucket/edge feasibility, matching donor and
receiver amounts, accepted<=requested, and checked numeric range remain enforced on the fast path.

### D. Compact journal and deliberate identities

New bundles use history format major 2, checkpoint format major 2, runtime recipe major 8, digest
schema 10, and independently versioned page and evidence schemas. Reserve those values in P1 after
checking they remain unused. Keep V8/V9 readers and their versions intact. Do not automatically bump
unaffected binary section schemas; add new registry entries for changed payloads.

Journal one logical `TickCommitV1`, split into bounded blocks if necessary:

- lineage, completed tick, executor/recipe identity and predecessor commit root;
- ordered accepted/applied input batch reference and deduplication frontier;
- complete continuation root and per-domain physical roots;
- compact checked conservation/flow summaries per participating partition;
- deterministic activity/change counts and partition dependency summary;
- trace/evidence schema registry identity required to reproduce witnesses.

No per-cell transition, rejected attempt, before/after fingerprint, receipt or cause-edge row is
required in this journal. Per-cell physical deltas live in current state and checkpoint pages, not
in an append-only witness stream. If a future operation truly consumes an irreproducible external
result, that result is an input and must be logged before use.

Submission and acceptance of external commands have distinct meanings. A submitted command is a
proposal; `Submitted` is not a durability acknowledgment. At the next tick's staged input-admission
step, before Physics reads, validate proposals in explicit `(requested_tick, producer_id,
producer_sequence)` order, reject duplicate keys and either reject invalid payloads or add accepted
future commands to continuation-owned pending input state. The tick journal records acceptance
decisions and applied-command references. This admission step belongs to the existing whole-tick
proposal/commit transaction, not an out-of-phase mutation of the world. Register its V10 producer
as stable ID 12, with no RNG, before Physics in the execution-rank table; keep existing stream IDs
0–11 unchanged. The API returns `AcceptedDurable` only when the tick containing acceptance is forced
durable; rejection responses state whether they are merely validation responses or durable recorded
outcomes. On replay, feed recorded admission batches, not live arrival timing. Inputs already queued
for a future tick survive because they are continuation pages and the acceptance tick is durable.
No free-running input thread mutates `C_t` or reorders a batch based on wall time. The accepted tick
assignment is itself part of the external input record. Current worlds have no runtime external
input producer, so the empty-admission path must be exactly inert for their numerical comparison.

Use BLAKE3 with distinct domains and explicit length prefixes for all new identities:

```text
PhysicalRoot_t = MerkleRoot(canonical physical-value pages)
ContinuationRoot_t = MerkleRoot(all continuation pages + recipe reference + time)
CommitRoot_t = H("cf/commit/v10", CommitRoot_(t-1), tick, E,
                 canonical_input_batch_digest, ContinuationRoot_t,
                 canonical_compact_audit_digest, trace_registry_digest)
ExperimentRoot_t = H("cf/experiment/v10", lineage_genesis, E,
                     PhysicalRoot_t, ContinuationRoot_t, CommitRoot_t)
```

Physical identity excludes presentation, derived witnesses, cache policy and incidental trace
allocation; continuation identity additionally includes origins, counters and pending work. Both
are reported to avoid confusing equal physical values with equal futures. Identical histories have
equal commit roots regardless of fsync groups, compression, segment layout or optional evidence
materialization. A full materialized trace has its own versioned `EvidenceArtifactRoot`, never
substituted for the commit root. A matching root is an identity/integrity check, not proof of the
correctness of an equation or a semantic “causal strength” score.

Choose a canonical binary Merkle radix tree over page keys; branch factor 16, domain-separated leaf
and internal hashes, children in nibble order, explicit empty-child digest. Keys are
`(domain_schema, chart, stable_partition, page_kind, page_ordinal)`. Check in golden roots, empty
tree rules, insertion/deletion rules and canonical byte order. Dirty-page hashing visits changed
pages and affected tree paths; a full-tree oracle recomputes the same root. Persist commit roots
directly; do not serialize private `blake3::Hasher` state or rescan old records to resume hashing.

### E. Paged continuation checkpoints and current-state startup

Bundle layout for new worlds:

```text
bundle/
  identity                 # format, lineage, immutable recipe/executor references
  catalog.sqlite           # commit groups, checkpoint roots, input ranges, sparse block locations
  journal/                 # bounded immutable blocks, hash chain, bounded active tail
  pages/<digest>           # immutable typed continuation pages
  manifests/<digest>       # authenticated persistent page map / checkpoint roots
  evidence-cache/          # optional bounded derived artifacts; never required to resume
  compatibility/           # explicit legacy prefix and migration proof references, when present
  staging/                 # unpublished owned objects
```

Persist whole immutable pages initially. Default max decoded page is 1 MiB, max decoded journal
block is 4 MiB. A logical tick/checkpoint may reference many such objects. There is no cap on total
world bytes expressed as one frame, hydrology section or snapshot buffer. Every decoder still has
per-object/count/length bounds and checked arithmetic. Manifests use a persistent tree, avoiding a
full N-entry manifest rewrite for every changed leaf. No unbounded `Vec` holding the complete world
is permitted in the save path. Disk quota failures are typed errors, not new physical ceilings.

Partition current grid data by existing spatial chunk and domain; subdivide a large payload into
stable row-major pages. Storage partitions do not define physical adjacency. Non-spatial cognitive
and institution objects use stable object ranges. Store immutable substrate/topology/recipe data
once, separate from dynamic volumes/energies/continuation origins. New pages are content-addressed;
unchanged page references are shared without rewriting. Lossless zstd level 1 may wrap each page
after the uncompressed format is verified; the logical digest covers decoded canonical bytes.
Store codec ID/version, encoded/decoded bounds and checksums. Different compression bytes cannot
change simulation or commit identity. Report both compressed and decoded sizes and compression CPU.

Default historical checkpoint interval is **64 completed ticks**, plus genesis, explicit Save and
before executor upgrade/fork. It is an operational setting excluded from physical/commit identity.
Changing it can change recovery work and storage size, not the trajectory. Do not trigger a full
checkpoint from the number of detailed diagnostic bytes. Retain all published checkpoint manifests
and their reachable pages; no automatic coarsening/GC of historical coverage in this plan. Fixed
interval bounds replay distance, not total archive growth. Identical immutable pages are deduplicated
but a fully dynamic world may still rewrite every dynamic page each interval.

Save publishes a manifest for current state. Optional snapshot export is a streamed bundle package
of manifest plus reachable page/input/executor references; a single V1 envelope is a legacy export,
not the new world's size limit. Ordinary import of raw/untrusted pages checks constructors, page
hashes, cross-page contracts and the complete continuation root before exposing a runtime. A page
whose hash is valid but physical contents violate domain contracts is still rejected.

Normal open:

1. Acquire writer lease and recover the small catalog transaction boundary.
2. Read format/recipe/executor compatibility and selected committed root, not all old generations.
3. Traverse and verify the selected checkpoint's current page map and consumed pages, validate the
   materialized continuation and cross-page topology/conservation invariants.
4. Replay at most the tail since that checkpoint, checking **each** tick's continuation root,
   ordered inputs and compact obligations against the committed journal.
5. Rebuild only declared execution caches. Publish the current state and the exact durable/logical
   frontiers. Do not load or validate old evidence indexes.

Expected open complexity is `O(current_state_bytes + K * current_tick_work + log(checkpoint_count))`,
not `O(all historical records)`. Clean save at the head makes K zero. Bounded tail replay must not
be mislabeled constant-time startup. Page maps need random lookup/traversal by the selected root;
reading every historical manifest to find the latest checkpoint is forbidden.

Expose `CurrentStateVerified`, historical coverage and `ArchiveAuditStatus` separately. The last is
`NotScrubbed`, `VerifiedThrough(root)` or a typed corruption result. Normal open need not detect a
corrupt ancient page that is not consumed by current state. When a historical query consumes that
page, verify it before use and return `IntegrityError` on failure. `archive verify --full` walks
all reachable manifests/pages/journal objects and checks completeness and roots; it is explicitly
linear, cancellable and separately timed. No “background verification passed” status before it
finishes. Missing old data must never become an empty history or a successful historical claim.

### F. Durability and failure semantics

Retain one authoritative local writer and SQLite WAL/FULL for the **small** visibility catalog. It
holds rows per commit group/block/checkpoint/input range, not per virtual event. Query indexes are
derived caches outside authoritative commit. Removing SQLite entirely is unnecessary for the main
improvement; a custom database engine would add risk without removing event amplification itself.

For durable publication: write complete journal/page/manifest objects, flush and fsync new files,
sync new directory entries, commit one SQLite transaction naming exact immutable roots/ranges with
FULL durability, then acknowledge that durable frontier. An atomic tick spanning many blocks is
visible only through its complete commit descriptor. A crash before the catalog commit leaves old
state plus orphans; after it, all referenced objects must exist or open fails closed. No promotion
of orphan files, partial ticks or unacknowledged tails. No deletion of unknown objects on open.

Logical simulation publication and durable acknowledgment are distinct. The in-process whole-tick
transaction holds unpublished typed page/delta replacements; failures before logical publication
restore all domains, scheduler/system times, input cursors, IDs and origins. A later I/O failure
cannot retract a durable tick: freeze further writes with a typed error and offer explicit reopen
from the reported durable root. Do not throw an ordinary rolled-back-tick error after durable commit.

Modes: `EveryTick` waits for durable acknowledgment before returning success; `GroupCommit` permits
at most 32 completed unforced ticks and 8 MiB of queued input/commit blocks. It requests a flush at
250 ms. A dedicated bounded writer can flush completed journal groups while a new numeric tick is
running. Queue exhaustion blocks at a tick boundary; no unbounded “asynchronous” backlog. Timed
flush affects storage only. If the timer/writer cannot meet a deadline, report observed durability
lag; promise no hard 250 ms guarantee on arbitrarily stalled devices. Save/shutdown force and await
the exact frontier. Recovery reports known complete unpublished tail records and separately reports
unaccounted bytes; it cannot know ticks whose bytes never reached storage.

A checkpoint writer may retain at most one immutable pinned state generation. If it falls behind,
backpressure at the next required checkpoint prevents unbounded copy-on-write retention and an
unbounded replay interval. At a required checkpoint tick (64,128,...) the catalog transaction that
first makes that tick durable must also publish its checkpoint root; it cannot acknowledge tick 64
while the latest published checkpoint remains tick 0. Numeric execution may continue speculatively
within the bounded logical queue while those pages are written, but durable publication waits for
that checkpoint. If it fails, retain the prior valid durable root and report a typed storage-blocked
state. This makes the claimed <=63 durable tail ticks true, rather than quietly allowing two or more
checkpoint intervals after an asynchronous checkpoint failure. Operational policy changes are
explicit and change the advertised recovery bound.

### G. Historical replay and Explanation

`HistoricalReplayService` belongs to a new runtime sibling module family, not the live simulation
lock. It pins `(lineage, target_commit_root, executor, query_schema)` and reads immutable storage
through a separate read connection. Start with **one bounded replay worker per world** and deduplicate
identical jobs. Additional queries queue or attach; they cannot spawn unbounded full-world clones.

Request contract includes target tick/range, objective or subjective subject scope, requested
operations/fields, max replay ticks, max decoded bytes, max witness nodes, output byte/page budget,
CPU/wall budget and cancellation token. Defaults: 256 output records / 4 MiB page, 64 supporting
trace references per claim, 64 replay ticks per slice, 256 MiB selected-witness workspace, and 50 ms
cooperative work slices. A full-world continuation has its separately admitted state-memory budget;
the 256 MiB witness limit is not a misleading limit on all replay memory.

Algorithm:

1. Find authenticated checkpoint at/before target. Verify required recipe/executor and input coverage.
2. Restore a separate continuation state. Run the same kernel without audit to the first requested
   tick, then with `SelectedAudit` on requested ticks/subjects/operations.
3. Verify every traversed committed continuation root and compact conservation obligations. Requested
   witnesses bind to exact checkpoint/input/commit roots and evidence schema, not a mutable “latest”.
4. Serve a bounded typed page with stable event addresses, availability, verified coverage and a
   continuation cursor. Cache only completed verified witness pages.
5. For a parent older than the checkpoint, schedule another replay interval using that parent's
   address. Preserve deduplication/visited sets and query budgets across slices/cursors.

Availability states: `Ready`, `ReconstructionRequired`, `Running`, `Partial`, `Unknown`,
`UnsupportedExecutor`, `Missing`, `IntegrityError`, `Cancelled`. Distinguish materialization status
from claim confidence. A supported claim can use a verified complete local witness even while a
larger ancestry traversal is partial, but its precise supporting scope must be explicit. A claim
that requires unseen parents remains Unknown/Partial. A limiter's rejected amount, absent input,
unavailable memory, and an actually zero transfer must remain distinguishable.

The initial correct replay implementation is whole-world numeric replay with selected evidence.
No assumption that a geometric radius contains the causes. Partition dependency summaries record
which domain partitions were read, including long-range references and global inputs. P10 may
enable smaller replay scopes only for certified kernels whose full read closure is computed and
verified. An uncertified operator or unresolved dependency promotes the request to full-world
replay; it never substitutes a stale halo or invents a boundary. Highly connected causal history may
require many intervals and the whole world. Exact arbitrary past queries have no universal constant
latency bound. Broad “find every event” or descendant searches may require a separately built,
explicitly partial index; the normal tick does not eagerly build that index.

Limit evidence cache to 256 MiB/world by default, with an explicit pin/quota mechanism for exported
research artifacts. Keys include lineage, commit root, executor and query/evidence schema. Eviction
cannot alter history availability beyond returning ReconstructionRequired again. Deleted/corrupt
cache bytes are recomputed or rejected, never taken as authoritative support. Cursors pin roots,
not active-file paths; append/seal cannot change an existing answer. Admission/cancellation and
index construction release the live runtime lock before file I/O or replay.

Epistemic replay restores the subjective state that existed at target time, including memory and
accessible signals. Never answer an agent-perspective question from later beliefs or the global
objective state. Current memory/testimony limitations stay explicit; this redesign does not
implement the full proposed INV-041 system.

### H. Data layout and exact numerical work

Hydrology uses dense chunk-local arrays for surface/soil/groundwater quantities and last-change
addresses, separate immutable substrate arrays, and contiguous edge storage. Keep a stable
chart/chunk-to-dense-slot map at boundaries. Precompute valid same-chart face endpoints, exterior
boundaries, head coefficients and edge adjacency against topology/substrate/metric epochs. Rebuild
only on causal topology/terrain/parameter/representation changes. Caching generated terrain is
allowed only with the same canonical terrain input and explicit invalidation; do not cache a trace
anchor as if it were a terrain coefficient.

Reuse arrays for pre-state, deltas, demands, donor caps, receiver caps, grants and exact totals.
Process a canonical face list once. Donor/receiver incidence is CSR-like sorted offsets over that
face list. Largest-remainder ties use the original canonical physical key order. Numerical kernels
need no BTreeMap lookup or heap allocation per cell/transfer in the steady state. Sorted sparse
maps remain reasonable for rare, dynamic non-grid relationships.

Retain existing constitutive grouping and current coarse/fine numerical semantics in the first
exact port. Cache its membership against level/topology/metric/substrate epochs. A singleton group
executes its identical formula directly; no input tree/process witness construction occurs without
audit. Multi-member rounding remains bit-exact. Do not group infiltration/percolation using a
different key merely because lateral conductance is irrelevant to that operator: changing grouping
can change integer aggregate rounding and is a separate model revision.

Split hydrology `evolution.rs` along numeric substage ownership as part of this necessary port:
`numeric/{forcing,vertical,routing,conveyance,conservation,workspace}.rs`, with a separate audit
adapter and unchanged public facade until integration. Avoid a generic ECS rewrite or a new giant
`runtime.rs`. Use similar narrowly owned workspaces for mana/thermal where measurements justify it.

### I. Deterministic parallelism and safe active work

Parallelize within frozen numerical operators before attempting concurrent cross-domain scheduler
phases. The live runtime has one simulation owner; it borrows immutable page slices for proposals
and installs accepted replacements at barriers. Observer/replay owns immutable generations. A
single coarse lock for short publication is acceptable; per-cell or worker access to
`Arc<Mutex<RuntimeState>>` is not.

Fixed stages for hydrology routing:

1. Partition the stable face array into deterministic ranges; calculate raw demands independently.
2. Reduce demands per donor in canonical face-key order, computing integer proportional caps.
3. Reduce capped demands per receiver in the same specified order.
4. Calculate each final face flux exactly once; accumulate checked per-cell deltas into disjoint
   cell ranges from the sorted incidence arrays.
5. Check feasibility and conservation, then atomically publish the tick after all domains pass.

No racing atomic updates of physical values, unordered float reductions, work-stealing-dependent
RNG, or per-worker rounding. Use Rayon only for independent ranges. Parallel task boundaries are
operational and cannot change address/rounding order. Preserve legacy RNG streams in the legacy
executor. V10 explicitly pins stable producer IDs with golden sequences matching existing
registration IDs 0–11 where the corresponding old systems are preserved; do not confuse event
schema IDs 10/20/etc. with scheduler RNG IDs. Use named ChaCha12 with the historical seed packing
and frozen sampling functions; test equivalence to locked `StdRng` before replacement. If a future
operator needs per-entity independent randomness, register a new stream schema/engine version,
rather than silently changing the draw sequence of existing worlds.

Exact inactive-tile skipping is allowed only when a kernel proves zero output and zero execution
state changes for an interval from declared inputs. For hydrology, the first certificate covers
zero surface/soil/groundwater/edge storage, no due forcing, no open-boundary inflow mechanism, no
nonzero inbound demand, and unchanged topology/parameters. Neighbor dependencies and scheduled input
times invalidate it. Advance required clocks/compact zero obligations algebraically, preserving
last-change references. Nonzero standing terrain/mana emission, diffusion/decay or cognitive memory
updates are not skipped because no observer is nearby. Dense wet worlds use the dense path.

No new approximate AMR or asynchronous physical timestepping is included. Current hydrology already
has approximation through its accepted resolution policy; preserve it under the same recipe and
measure fine/coarse separately. A future genuine coarse-state model would need new discretization,
error indicators, integer conservative restriction/prolongation, flux reconciliation, promotion
policy and cross-domain error budgets. Finite coarse totals cannot encode arbitrary fine history.
That model needs its own accepted physics plan; it is not a hidden task for a cheaper executor here.

### J. Legacy compatibility and long-lived executors

V9 bundles keep their original canonical records, IDs, roots and decoder behavior. Open them through
the existing legacy path. Do not silently rewrite them or reinterpret their digest as V10. V8
migration stays supported by its current explicit matrix and proof.

An explicit `upgrade-to-v10` operation verifies a V9 archive with its legacy reader, restores a
verified completed frontier and maps continuation origins to tagged `LegacyRef`s. It publishes a
new V10 child lineage with a proof containing source identities, typed field correspondence,
coverage, executor compatibility and the exact fork frontier. Preserve the immutable legacy prefix;
historical queries before the fork use that prefix. Build an authenticated sparse prefix-block
manifest during this one-time verification so future V10 opens need not scan the old catalog.
No copying of an unbounded legacy trace graph into live V10 state. A missing prefix yields explicit
historical unavailability; source corruption fails the upgrade. Fresh V10 worlds have no such cost.

Do not compact a V9 prefix into an input-only archive unless a separate full replay proves input
completeness, all intermediate state/frontier correspondence and witness equivalence for its exact
executor. This plan requires a safe upgrade path, not destructive retroactive conversion of every
existing archive. The original 8.3 GiB archive is not deleted as an optimization.

Retain executable semantics, not just decoders. A V10 recipe references a versioned executor module
and numerical/RNG schemas. Each supported executor remains registered and golden-tested; an
unavailable executor returns `UnsupportedExecutor`. Preserve source/dependency checksums and
offline-rebuild instructions with release archives. A binary's presence or a Git SHA alone does not
prove future portability. Imported bundle code is never executed automatically; select only trusted
registered executors. Retiring an executor requires an accepted lossless migration covering all
historical replay, not merely a converted final checkpoint. Until that exists, retain it.

## Primitive vs emergent review

Primitive: numeric carriers, geometry, physical and subjective continuation state, explicit inputs,
deterministic transition rules, stable identity, conservation and causal dependencies. These remain
authoritative. Primitive causal information can be encoded as a reproducible computation and its
inputs; eager graph nodes are a materialization choice.

Derived: full transfer receipts, before/after evidence hashes, terminal aggregation scaffolding,
reverse indexes, narrative, analyst classifications, historical query caches and performance
telemetry. A currently “diagnostic” field proven to affect execution moves into continuation until
an equivalent explicit rule replaces that use. Do not discard it by naming it derived.

### Alternatives and decisions

| Alternative | Benefits | Limits / decision |
| --- | --- | --- |
| Prepared-statement tuning, batched SQL, compression of V9 events | Low-risk incremental savings; useful baseline controls | Leaves O(all transitions/causes) storage and eager construction; not the target architecture |
| Full canonical DAG in a better KV/LSM/columnar store | Better locality than normalized SQL; direct historical lookups | Changes constant factors, not event/evidence volume; cache format only if measured query load needs it |
| Store physical deltas for every changed cell each tick | Cheap random-time reconstruction and simple replay | O(N*T) writes in a fully active field; optional derived query accelerator, not mandatory authority |
| Seed plus replay from genesis | Minimum storage | Incomplete without inputs/versioned engine; unbounded query/recovery latency; rejected as sole archive |
| Checkpoints plus inputs plus verified commitments | Removes eager witness volume, bounds local temporal replay | Chosen; pays checkpoint writes and query computation, must retain executor semantics |
| Eager high-level events with sparse low-level logging | Appealing small archive | “Significant” semantic selection can lose unforeseen causes; rejected unless everything omitted is exactly replayable |
| Purely reversible simulation | Potentially cheap backward stepping | Dissipation, clipping, deletion, cognitive forgetting and integer rounding need lost information; not a general replacement |
| Approximate AMR / temporal subcycling | Can reduce physical work below full fine-grid cost | Requires new physical/error contracts; later work, no unverified approximation in this replacement |
| GPU first | May accelerate dense stencils | Current graph/SQL/open costs remain; accelerator trait is only a name/availability stub; defer until CPU profile/crossover |
| Distributed/multi-writer world | More resources | Deterministic coupling/recovery become harder while local amplification persists; defer |

These choices preserve future access to low-level causes without making “interestingness” an
authoritative semantic filter. The cost moves to checkpoint creation and actual inspection; it does
not disappear and must be reported there.

## Non-goals

- Implementing anything during this research task, accepting the proposal automatically, or running
  a long/heavy benchmark without the required operator authorization.
- Changing hydrology/thermal/mana equations, canonical integer rounding, current coarse-face
  selection, tick duration, bootstrap recipe values or agent sensory access to meet a timing gate.
- Permanently reducing the active region, disabling forcing/thermal/mana, dropping rejection
  evidence, weakening durability, or answering incomplete queries as supported.
- Producing instant arbitrary whole-history graph traversal, retaining unlimited query caches,
  asserting flat disk use for indefinitely dynamic worlds, or inventing ecosystem/civilization load.
- A generic ECS rewrite, new database engine, network/cloud archive, automatic history pruning,
  GPU backend, approximate new physics model, UI redesign or optional LLM work.

## Implementation stages

### Execution rules and dependency map

Each row is an independently reviewable wave. Dependencies are mandatory. Follow repository
test-first requirements. Every green implementation wave needs an explicit-path local checkpoint
commit; record its hash, actual checks and evidence in Progress before beginning the next wave.
Inspect staged and unstaged diffs and preserve unrelated work. No checkpoint of a RED state.
If a required architectural equivalence cannot be proved, stop that dependent wave with the exact
counterexample in this plan; do not ask an executor to improvise different semantics.

Suggested new file names below define ownership/seams; existing private helper names may vary.
They are not claims that those files already exist. No broad source-tree rewrites are authorized.
The coordinating executor owns integration and Git state. Separate agents are optional only under
the execution task's explicit delegation authorization.

| Wave | Depends on | Deliverable | Exit gate |
| --- | --- | --- | --- |
| P0 | Research baseline | Profile and faithful correctness oracles | Attributed costs and reproducible failing performance scenario |
| P1 | P0 | Accepted contracts, inventory, format/address goldens | No unresolved execution-state or versioning decisions |
| P2 | P1 | Pure kernel/audit boundary, continuation origins | Identical numeric continuation with/without audit; no history reads |
| P3 | P2 | Paged state, roots and bounded object codecs | Full/incremental roots and streaming roundtrips exact |
| P4 | P3 | Input/commit store, durability, checkpoint lifecycle | Fault matrix and bounded startup pass |
| P5 | P2, P4 | Lazy historical replay and verified witnesses | Eager/lazy historical equality and corruption controls |
| P6 | P4, P5 | Versioned API/observer/CLI and legacy upgrade | Real user flows preserve functionality |
| P7 | P2, P3 | Dense exact hydrology/field workspaces | Numeric oracle exact; no per-transfer allocations |
| P8 | P7, P4 | Deterministic parallel proposals/reductions | Thread/order stress exact, full-flow improvement |
| P9 | P8, P6 | Exact inactive certificates and larger topology recipes | Sparse exactness and genuinely active million-cell run |
| P10 | P5, P9 | Certified scoped replay, bounded cache/index work | Closure correctness and inspection interference gates |
| P11 | P0–P10 | Representative performance/correctness campaign | All final gates, documentation and actual evidence |

P5, P7 and later waves do not authorize parallel agents; the execution request did not request delegation.
P6 can expose experimental V10 functionality after its own gate, but the production default changes
only in P11. Do not force users onto a format without historical Explanation and compatibility.

### P0 — Establish attributed baselines and semantic oracles

**Own:** `crates/causafera-runtime/src/benchmark*.rs`, a new runtime-only
`examples/simulation_cost.rs`, bounded instrumentation in the existing numeric/history modules,
direct tests, and `docs/performance/evidence/performance-redesign/`. Reuse the exact production wet
configuration in the observer hydrology harness without building a desktop shell as a requirement.
Do not optimize while measuring.

1. Freeze HEAD, source status, lockfile, toolchain, release options, CPU affinity, filesystem and
   storage path. Copy recipe parameters from the existing harness into a shared canonical workload
   builder, with a test that the old/new builder encodes identical validated configuration.
2. Capture 1/3/12-tick wet and dry/vertical controls in fresh subprocesses. Use hard 45-second
   process budgets for legacy short shards; preserve completed samples and report timeouts. The
   archived 100-tick report is evidence already, not a compulsory 20-minute rerun.
3. Add exclusive/nested phase timers, allocation counters/bytes, live/peak memory, history lookups,
   frame encodes/decodes, SQL statement/row counts, hashes/bytes, journal bytes, checkpoint count,
   clone/copy bytes, fsync and catalog latency. Thread CPU plus wall time must cover worker threads;
   `/proc/thread-self/schedstat` alone cannot measure a future parallel engine's CPU.
4. Split a tick into numeric substages, proposal/witness/DAG creation, causal validation/order,
   evidence encoding/hash, store append/indexing, sync, checkpoint, boundary validation and summary.
   Split open into catalog recovery, segment verification, checkpoints, index validation/rebuild,
   digest reconstruction, current import, replay and cache construction. Count repeated full scans.
5. Use `perf record -g`/`perf stat` when installed and permitted, or bounded `samply`/allocator
   instrumentation without privileged changes. Missing profiling tools must be recorded; do not
   install packages through a blocking sudo prompt. Structural counters and timers are mandatory
   even when sampling is unavailable. Measure instrumentation overhead against untimed controls.
6. Capture per-tick typed numerical projections and continuation fields from the legacy executor.
   Include source anchors as a separately mapped projection. Pin small golden inputs/outputs for
   every substage, a wet 12-tick cross-domain world, and populated contact/mana/thermal scenarios.
7. Record an Amdahl-style attribution from measured exclusive times, including I/O/wait and
   unclassified time. A stage with >10% unexplained wall time cannot pass profiling closure. Do not
   infer “solver cheap” by subtracting timings collected from different workloads.

**Tests/acceptance:** timers do not change bytes/roots/RNG; counter totals reconcile with emitted
records; old fixture/golden tests unchanged; repeated short workload reports raw samples and actual
budget failures. `simulation_cost baseline --case wet9 --ticks 3 --repetitions 3 --budget-seconds 45`
is the required new harness shape. It emits explicit success/timeout/error statuses, never a partial
sample labeled complete. Checkpoint the harness and the faithful failing performance receipt.

### P1 — Accept contracts and freeze the continuation specification

**Own:** new `RFC-PERSIST-003`, `ADR-007`, scoped updates to TRACE/PERSIST/HYDRO/EXPLAIN documents,
invariant clarifications, `runtime/src/continuation_inventory.rs`, core address/registry types,
codec goldens and this plan/backlog. No runtime behavior switch yet.

1. Accept the conflict table above, status and supersession scopes. Re-scope TODO-PERF-004 to exact
   capabilities rather than old record identity; keep old V9 identity tests under legacy support.
2. Inventory every runtime/system/scheduler/domain field and all execution-time history readers.
   For each persist/derive rule name its owner, binary schema, root contribution, reader, invalidation
   rule and direct test. Include fields absent from old physical digests and current RNG/time state.
3. Specify the 32-byte addresses, collision-free subject registries, legacy references, branch rules,
   phase/producer rank tables, operation ordering, CausalSet range encoding and overflow handling.
4. Freeze typed numerical and continuation projections for V9→V10 comparisons. Explicitly list the
   only allowed differences: evidence storage, event address representation, derived aggregation
   nodes, roots/format versions and telemetry. No numeric field, subjective state, schedule, forcing,
   rounding, residence, face selection, RNG result or causal carrier can be excluded by convenience.
5. Freeze page-key bytes, Merkle rules, commit/input ordering, executor compatibility, multi-block
   atomic publication, durability acknowledgment, audit-status and query/error semantics. Add
   current/legacy version matrix; unsupported-major controls land with their codecs (P3, P4).
6. Freeze RNG vectors and historical sampling algorithms; map observed scheduler registrations to
   explicit stable IDs. Assert `Phase::ALL`'s seven execution phases; do not follow stale “eight-phase”
   prose in the maturity matrix. Record, rather than normalize away, all discovered discrepancies.

**Tests/acceptance:** each continuation field has a resume-influence or exact derivation test;
unclassified additions fail; address uniqueness/order, branch/legacy resolution and canonical-codec
goldens pass. An unresolved field reader blocks P2. Amended 2026-12-28 (D24): cache-policy root
invariance and unsupported-major controls move to P3/P4, which create what they test.

### P2 — Decouple numeric execution and provenance materialization

**Own:** core transition/audit types; domain hydrology, thermal, mana adapters; runtime domain
orchestration, pattern origins, resolution/actor/bootstrap provenance adapters and direct tests.
Retain the legacy engine in explicit modules; do not edit V9 golden outputs.

1. Introduce typed immutable transition inputs, reusable numeric workspace, provisional continuation
   replacements and `NoAudit`/`FullAudit`/`SelectedAudit` taps.
2. Port hydrology without changing the nine substages, group arithmetic or face selection. Build
   detailed witnesses only through audit. Online feasibility and conservation always execute.
3. Port thermal, mana, material gates, bootstrap, resolution and actor adapters. Replace execution
   graph traversals with inventory-defined origin/continuation rules, maintaining actual carrier
   dependencies. Stable event addresses replace global trace allocation for new worlds.
4. Add `advance_tick() -> TickCommitSummary` as a cheap headless operation. Keep `tick()` as a
   compatibility convenience that also requests a read model; `run_ticks()` advances cheaply and
   builds only the requested final model. Cache read models by immutable continuation root. Do not
   omit commit/root work from the benchmarked production call.
5. Change whole-tick staging to ownership-moving page/delta replacements with exact rollback.
   Validate each new transition once. Revalidate immutable schema/topology at construction/change;
   import remains a full consumed-state trust boundary. No repeated retained-receipt validation or
   hydrology-section encoding during ordinary ticks.

**Tests/acceptance:** V10 NoAudit and FullAudit continuation roots equal at every tick; V10 typed
numeric projection equals V9 at each substage for P0 oracles, including non-singleton homogeneous
groups and limiter/overflow failures. An injected history-reader panic proves no ordinary V10
transition consults cold/evidence history. All actual future-influencing origins survive save-state
extraction. Audit tap failure cancels a diagnostic job and cannot partially mutate live state.
NoAudit allocation counters show no per-cell/transfer event/evidence allocations. This stage may
still use initial nonoptimal numeric containers; it must already eliminate graph construction.

### P3 — Paged continuation state and incremental roots

**Own:** persistence page/manifest/root codecs, runtime continuation serialization inventory and
snapshot adapters, geography/domain page layouts and focused tests.

1. Implement bounded page codecs and persistent authenticated page map. Separate immutable physical
   parameters from dynamic state and origin pages. Enforce checked lengths before allocation.
2. Implement physical, continuation, commit and experiment V10 roots plus independent full-rescan
   oracles. Hash each changed page once per committed tick; publish cached roots for polling.
3. Stream checkpoint page writing/reading, deduplicate unchanged pages and bound buffers by workers
   and page cap. Add lossless zstd wrapper after byte-identical uncompressed roundtrip tests pass.
4. Remove whole-world envelope/frame caps from V10 and keep them enforced for legacy formats.
   Explicitly test a multi-page state larger than the legacy 256 MiB envelope with a bounded
   synthetic codec fixture, plus a real larger production world in P9.

**Tests/acceptance:** canonical bytes independent of insertion order, memory layout, buffer size,
thread count and compression; incremental roots equal full-tree roots after replacements,
deletions, object creation and no-op ticks; continuation roundtrip followed by advancing is exact.
Malformed count/offset/overlap/duplicate-key/unknown-schema/trailing/truncated/decompression-bomb
controls return typed errors; changing the hash cache policy moves no root. Peak serialization scratch <=16 MiB with one writer, excluding
already admitted current state and immutable pinned generation. No full-world copy to serialize.

### P4 — Compact durable store and bounded recovery

**Own:** new persistence journal/catalog/writer/recovery modules, runtime bundle/checkpoint
coordinator, CLI experimental bundle commands and storage fault tests.

1. Implement compact accepted-input journal and per-tick commit descriptors, including empty input
   batches, future accepted inputs, validation/deduplication outcomes and external input ordering.
   Current recipe forcing remains recipe/continuation data; deterministic internal domain messages
   are not reclassified as external inputs to hide computation.
2. Implement bounded multi-block atomic ticks, directory/file fsync order, small catalog publication,
   acknowledged frontiers, one bounded writer queue, EveryTick and GroupCommit modes.
3. Add genesis/64-tick/Save checkpoints, pinned state/backpressure, selected-root open and bounded
   tail recovery. Replace “reconstruct hash by reading old history” with persisted commit roots.
4. Implement normal current-state verification and explicit full archive scrub. Derived indexes are
   neither startup prerequisites nor trusted for proving absence of events.
5. Provide structured counters for bytes/objects read at open and bytes/rows written per tick. Add
   failpoints before/after write, flush, fsync, rename, directory sync, catalog commit, acknowledgment,
   checkpoint publication and queue handoff. Distinguish durable commit from response delivery.

**Tests/acceptance:** subprocess crash matrix for both modes; prefix or complete next publication,
never a mixture; no tick success beyond durable root in EveryTick; blocked writer/queue backpressure
bounded; no ghost applied inputs or duplicate future input application. Slow-I/O timer tests expose
real lag rather than claiming 250 ms. Old unreachable corruption does not fail current-only open but
does fail a query/scrub that reaches it; current-page/journal-tail corruption fails before state
installation. Strict scrub is linear and cancellable. Clean head checkpoint open reads zero earlier
journal payload blocks. Tail open replays <=63 ticks under the default cadence.

### P5 — Reconstruct verified historical witnesses

**Own:** `runtime/src/historical_replay/`, history-reader adapters, domain evidence taps and
Explanation interfaces/tests. Persistence exposes only bounded immutable reads here.

1. Implement root-pinned whole-world replay using supported executor and complete accepted/applied
   inputs. Stream selected witnesses without storing a complete eager graph in the replay worker.
2. Add address lookup, parents, paginated children/ranges, typed hydrology/thermal/material evidence,
   conservation and negative-evaluation queries. Broad child search reports indexed coverage or
   performs budgeted replay; it cannot claim no children from an incomplete derived index.
3. Bind witness artifacts to committed roots and verify each replayed tick. Add cache, stable cursors,
   job deduplication, work budgets, cancellation and typed reconstruction/availability statuses.
4. Compare every emitted witness to FullAudit for small exhaustive worlds and selected larger
   scenarios. Cover rejected/unaccepted amounts, zero demand, absent forcing, earlier changed
   properties, long ancestry chains, branch prefixes and subjective-time queries.

**Tests/acceptance:** eager/lazy canonical witness bytes and typed claims equal for complete queries;
different query order/budget/cache state does not change the answer's facts or roots. Corrupt a
required old page/input/manifest, remove executor, alter audit/schema version and request unsupported
coverage: no supported claim. Cancellation changes no live roots/frontiers. Test a query crossing
many checkpoint intervals, not only the latest 64 ticks. Long traversals page with truthful coverage.

### P6 — Integrate observer/API/CLI and safe legacy continuation

**Own:** core/Explanation public reference types, observer API/wire/proto and generated bindings,
runtime integration, CLI, narrow frontend compatibility and migration tests. No UI redesign.

1. Add explicit V10 history/continuation roots, scoped event references and asynchronous query job
   results. Version affected read models and Explanation artifacts. Existing u64 `TraceId` fields
   cannot silently carry truncated V10 addresses. Add a new negotiated protocol capability and
   parallel fields/messages; legacy clients get supported legacy views or a clear unsupported
   capability error, never fake numeric IDs.
2. Provide experimental `create --history-format v10`, `save`, `open`, `resume`, `history query`,
   `archive verify --full`, `upgrade-to-v10` and migration-proof inspection flows. Command names
   must be documented with real `--help` tests once implemented.
3. Implement explicit legacy-prefix verification/upgrade with immutable source preservation,
   typed continuation mapping and authenticated prefix lookup manifest. Test V8→V9→V10 boundaries
   separately; do not infer unavailable legacy receipt coverage.
4. Adapt summary/raster provenance requests to new references; hot polling never requests deep
   replay automatically. Locales and presentation remain downstream. An old client cannot block
   a new headless session from executing.

**Tests/acceptance:** actual CLI fresh-save-resume and old-bundle upgrade flows; API negotiation and
observer source tests; 5-locale state/root equality; supported/partial/unknown rendering accurate;
legacy files untouched; source mutation/missing prefix/bad proof/unsupported executor rejected.
Replay/Explanation jobs proceed without the runtime lock. End-to-end contact→pattern→mana→material→
perception→subjective scene→action still has reconstructable causal and subjective evidence.

### P7 — Port hot numeric loops to dense exact workspaces

**Own:** hydrology numeric modules, geography field layout, cached topology/substrate and domain
workspaces; measured hot mana/thermal field paths; direct differential tests.

1. Build dense aligned quantity/origin arrays, stable slot maps and canonical face/edge incidence.
   Cache terrain/coefficient/group membership using inventory-defined dependency epochs.
2. Port forcing, vertical, donor/receiver routing and conveyance to reusable buffers. Bypass
   singleton allocation scaffolding but preserve exact integer formulas and coarse face selection.
3. Keep small reference implementation under test/legacy configuration. Compare each substage and
   final typed state, not just conservation or a digest generated by the same code.
4. Remove redundant whole-state clones and section serialization. Reuse output pages via double
   buffers/owned replacements while retaining rollback. Baseline allocator counts before/after.

**Tests/acceptance:** all V10 reference numeric/witness outputs unchanged; valid invalidation after
terrain/topology/boundary/metric/resolution changes; seam versus interior equality; no per-cell heap
allocation in steady NoAudit hydrology. Report retired allocation and byte-copy counts, not an
unsupported throughput conclusion. All current fine/coarse physical tests remain meaningful.

### P8 — Deterministic parallel field execution

**Own:** scheduler explicit registration/borrowing adapters, domain parallel workspaces and
deterministic reduction tests. No cross-phase speculative concurrency.

1. Move runtime ownership to a single simulation executor, borrowing disjoint/immutable domain pages
   into Rayon tasks. Keep small publication/read-model critical sections and immutable observer pins.
2. Parallelize independent demand/evolution calculations, then canonical donor and receiver
   reductions and disjoint delta application as specified above. Use checked wide sums.
3. Freeze RNG generator/sampling versions and stable producer IDs. Existing producers must produce
   the same stream outputs as P1 vectors regardless of registration container or thread count.
4. Run stress under 1/2/4/8/16/32 worker configurations, different deterministic tile partition sizes,
   reversed input enumeration and deliberately perturbed worker scheduling.

**Tests/acceptance:** continuation/physical/commit roots and audited witness bytes exactly equal;
same failures/rollback at overflow and rejected batches. Report wall/total CPU and allocation
traffic, NUMA/affinity when used. Parallel execution must improve representative end-to-end W1M by
at least 2x over the exact single-worker path on 16 physical cores; otherwise disable it by default
and leave this performance gate unresolved. No speedup requirement for tiny worlds.

### P9 — Exact active work and production scale envelope

**Own:** explicit topology recipe/config validation, causal bootstrap layout, domain activity
certificates and wake-up dependencies, workload builders and tests.

1. Add validated chart-rectangle active-region recipes in a new `runtime/src/active_region_recipe.rs`.
   Keep old Line/Area recipes exact. For scale workloads use a 32x32 chunk rectangle (1,048,576
   hydrology cells), a 16x16 rectangle (262,144), and smaller canonical rectangles. Resolve every
   chunk through normal causal bootstrap and explicit chart metric/boundaries.
2. Stream bootstrap and origin/subject registry pages; remove legacy radius/envelope assumptions
   from V10 without introducing a different terrain or hydro grid. Prove collision-free IDs across
   negative coordinates, seams and later region additions.
3. Implement the initial zero-state certificate and conservative neighbor/input wake-ups. Future
   certificates require an explicit proof and tests; no approximate threshold-based skipping here.
4. Exercise all-active wet, zero/dry, sparse forcing front and homogeneous/heterogeneous substrate
   workloads. Expose active/visited cells, faces, groups, wake-ups and actual nonzero transfers.

**Tests/acceptance:** dense and certificate paths equal per tick including roots, origins, inputs
and clocks; a forcing/neighbor/boundary/terrain change wakes the required work before consumption.
Million-cell wet activity cannot be replaced by dormant cells. Cross-chunk flux/topology and current
resolution rules remain exact. The new geometry recipe is a configuration capability, not an
observer-selected activation radius or a physical wall.

### P10 — Certified replay scopes and controlled inspection overhead

**Own:** domain dependency summaries/certificates, replay planner/cache/index worker and
interference/coverage tests. Do not alter live numerical behavior.

1. First certify hydrology and thermal fixed-radius substages with complete cross-chunk dependency
   closure across ticks, including donor/receiver competition, conveyance endpoints, forcing,
   resolution, origin references and any touched nonlocal domain inputs.
2. Persist compact per-partition dependency summaries in commit blocks. Their correctness is
   checked against FullAudit read sets. An overflow/nonlocal uncertified path marks the partition
   global; the planner falls back to full-world replay.
3. Reuse verified replay checkpoints/cache pages between queued jobs within the admitted budget.
   Build optional reverse/history-search indexes asynchronously as derived, authenticated artifacts
   with an explicit covered root/range. Do not write their per-event rows during normal ticks.
4. Compare scoped/full replay state at boundaries and selected witness bytes; include long-range
   dependency controls that defeat a naïve spatial-radius implementation.

**Tests/acceptance:** dependency under-approximation is detected by the read-set oracle and cannot
produce a supported claim; cache eviction/restart/incremental append stable; replay worker memory
admission and cancellation effective; W9 inspection interference gates below pass. Whole-world
fallback is an accepted correct result, but claiming scoped speedup requires real closure evidence.

### P11 — Final campaign, production default and close-out

**Own:** performance harness/report comparison, representative flow tests, documentation, backlog
and plan status. No new physics or unexplained architectural choices in this wave.

1. Run the correctness matrix and statistically repeated workload matrix below, with exact roots,
   actual input/activity/conservation checks and raw samples attached to source commit hashes.
2. Run long histories only after shorter performance gates permit them and operator limits allow
   the campaign. An interrupted/unrun campaign remains open; no revised-scope closure as a
   performance success. Split into <=60-second supervised shards where possible.
3. Publish the decomposition of tick/open/replay/save, all bytes including checkpoints and indexes,
   memory, device/CPU behavior, limits and confidence intervals. Store evidence under canonical
   `docs/performance/evidence/performance-redesign/`, not only temporary console artifacts.
4. Make V10 the new-world default only after all preservation and W9 gates pass. Preserve explicit
   legacy create/open for compatibility tests; deprecate it honestly in documentation.
5. Update actual status sources, close only proved TODO scope, move this plan to completed only
   when every required gate passes, and checkpoint the verified final documentation.

**Acceptance:** all final gates below, no unresolved correctness discrepancy or missing architectural
contract, runnable CLI/observer flows and full required validation. A measured million-cell limit
is reported as that workload's result, not as ecosystem/civilization capacity.

## Verification

### Independent correctness oracles

Use four different comparisons; none substitutes for the others:

1. **Legacy numerical oracle:** checked typed values at every relevant substage, not V9/V10 hash
   equality. This detects a refactor changing arithmetic while conserving totals.
2. **Continuation oracle:** fresh execution versus arbitrary save/open/resume points, including
   next-tick advancement and pending inputs/counters. Full serialization/root scan versus
   incremental root maintenance catches missing dirty pages and omitted future-influencing fields.
3. **Witness oracle:** same exact kernel with FullAudit versus selected/lazy replay, comparing
   canonical witness bytes, direct causes, typed values, rejected operations and claim support.
4. **Physical controls:** closed-form local cases and conservation/feasibility/negative controls
   independent of either implementation's digest. Existing physical tests stay in force.

### Required matrix

| Surface | Mandatory cases and assertion |
| --- | --- |
| Hydrology | All nine substages; one/multiple forcing inputs; largest-remainder ties; overflow/underflow; full donor and receiver; wholly rejected transfer; zero demand; open/closed/exterior boundaries; seam and conveyance competition; heterogeneous substrate; homogeneous non-singleton coarse groups; exact residual zero each committed tick |
| Thermal/material | Six-face transfer, seams, finite reservoir exhaustion, retained heat exchange, bounds and exact conservation; proof of per-transfer/aggregate agreement |
| Mana/pattern/resolution | Standing terrain, recurrence history, local gates/hysteresis, source propagation, exact existing resolution levels and face policy; no graph-lookup dependency; fine/coarse compared under their own recipes, not asserted equal |
| Actors/cognition | Production-bootstrap promoted actors; contact/perception/subjective-scene/action loop; failed actions; delayed effects; subjective memory/belief state and cause mapping; no Ground Truth identity leak |
| Replay/resume | Tick 0,1,2,3,7,8,9,31,32,33,63,64,65,99,100 and seeded random frontiers; no-input and accepted future inputs; both durability modes; no-op save idempotence; arbitrary cache eviction; replay across executor/version boundaries only with registered support |
| Order/parallel | Reverse input enumeration, canonical partition permutation, 1–32 workers, changed scheduling, page/tile buffer sizes; equal continuation/physical/commit roots and witness bytes |
| Observer | Headless/idle/normal/heavy, all five locales, query order, cancellation, disconnect/reconnect and older capability negotiation; identical authoritative results |
| History | Early evicted intervals, parent older than nearest checkpoint, many-interval ancestry, branch/common-prefix isolation, incomplete reverse index, zero/rejection queries, repeated cache hit versus cold reconstruction; honest scope/availability |
| Corruption | Every referenced current object kind, historical-only page/input, wrong lineage, recipe/executor/schema mismatch, missing prefix, truncated tail, invalid lengths, malformed compressed payload, recomputed checksum over physically invalid values; typed refusal, no fabricated support |
| Publication | Failure/crash at each write/sync/catalog/ack boundary; rollback all domains and identities before commit; postcommit I/O errors report committed frontier; writer/checkpoint queue starvation/backpressure; no mixed generations |
| Activity | Dense versus exact skipping; dry world wake-up by forcing, neighbor flux, boundary/metric/terrain change; nonlocal dependency forces global replay |

Exhaust small integer allocation states and small tile topologies; use seeded property tests for
larger combinations. Retain minimized counterexamples as fixtures. Fuzz bounded decoders and
cross-object constructors with deterministic failure receipts. A hash/root-only assertion is not
enough where typed physical outcomes or causal witnesses can be compared directly.

### Commands and evidence discipline

During implementation, run focused targets for the touched wave, then the affected crate suites.
Final required commands are the current contribution workflow:

```sh
cargo metadata --format-version 1 --no-deps
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo run -p xtask -- ci
pnpm lint
pnpm typecheck
pnpm build
node tools/audit/check-entry-points.mjs
node tools/audit/run-source-tests.mjs
git diff --check
```

Add focused V10 targets named for continuation, audit equivalence, page roots, journal recovery,
historical reconstruction, legacy upgrade, deterministic parallelism, exact activation and scale
workloads. Keep existing bundle/Explanation/import/hydrology/thermal tests on the formats they test.
Add protocol generation/compatibility and frontend tests when P6 changes those surfaces. Run the
dependency advisory check prescribed by CONTRIBUTING when introducing dependencies. The original research task ran
no build/runtime tests; execution checks are recorded separately below and the commands above
are not passes merely because they appear here.

An evidence record includes exact source SHA and dirty diff digest, command, workload/recipe and
input fingerprints, executor ID, toolchain/lockfile/profile, hardware/storage/affinity, timeout,
return status, full raw samples, correctness results and paths/checksums of durable reports. A
missing or expired artifact is not recoverable by restating a plan's historical pass claim.

## Benchmark plan

### Workload definitions

| ID | Production workload | Purpose |
| --- | --- | --- |
| W0 | Original `RuntimeConfig::new(20260731)`, hydrology disabled, no actors | Fixed overhead, no-domain regression control |
| W1 | Original one-chunk vertical wet hydro, explicit forcing, current other systems | Arithmetic/vertical allocation and trace tax |
| W9 | Exact nine-chunk conductive wet recipe from the archived report, 100 ticks, no actors | Critical acceptance; same world, all existing physics enabled |
| WH | W9 plus homogeneous substrate recipe and explicit fine/coarse runs | Group-membership/rounding and current resolution crossover; separate trajectories |
| WA | Eight promoted actors, one sensor each, bootstrap 512, contact/mana/material/thermal loop within validated cue budget | Cross-domain continuation and real cognitive work |
| W81 | 81 chunks / 82,944 hydro cells with conductive wet state | Existing maximum-layout intermediate scale |
| W256 | 16x16 chunks / 262,144 hydro cells, production bootstrap | Paged state and nontrivial scaling |
| W1M | 32x32 chunks / 1,048,576 hydro cells, conductive wet physical state | Fully active field CPU/memory/I/O scalability |
| WS | Same layouts, exactly dry regions and sparse explicit forcing fronts | Certified sparse work and wake-up scaling |
| WL | W9 at 100,1,000,10,000 ticks with intermediate continuation checkpoints | History age, storage slope and historical query cost |

For W1M report actual nonzero transfer counts, evaluated groups/faces, storage changes and other
domain activity. No populated-million-agent claim follows from an empty-resident field workload.
WA does not claim mature ecology/social behavior. Tick-to-simulated-time conversion uses the
declared domain timestep; do not invent “simulated days” from a raw tick counter.

### Measurement protocol

1. Compile once; exclude build. Fresh subprocess per workload/sample for isolated peak RSS and
   allocator state. Measure bootstrap separately. Production durability and periodic checkpointing
   stay enabled for acceptance; diagnostic NoAudit/no-store/FullAudit breakdowns are separate rows.
2. At least 3 independent fresh worlds and 20 measured 64-tick windows for cheap final workloads;
   warm up code/data explicitly and retain pre-warmup history age. For W9 also measure the exact
   tick-1→100 interval including cold-start ticks; do not compare a warmed steady window to 531.94 s.
3. Rotate/interleave case order on the same quiet machine. Report mean, median, sample stddev,
   p95/p99, min/max, per-tick raw samples and bootstrap confidence intervals clustered by process.
   Do not treat autocorrelated ticks as independent runs. Fewer expensive samples are diagnostic,
   labeled explicitly; a p99 from three samples is not a tail-latency claim.
4. Record complete wall and all-thread CPU, peak/steady RSS, bytes allocated/copied, decoded-page
   working set, sync/queue latency, SQL rows/statements, open/scrub reads, all durable file bytes,
   logical/uncompressed bytes, device writes where available and root/activity/conservation checks.
5. Measure EveryTick and GroupCommit separately on real `/data` storage. `/tmp` is tmpfs on this
   machine and must not stand in for durable disk. Do not change mount options or drop global caches.
6. For startup: clean Save at head versus unsaved durable tail; warm repeated open versus cold-process
   and best-effort uncached file reads. A fresh process does not imply cold filesystem cache. Report
   actual cache methodology. Benchmark `archive verify --full` separately.
7. Query workloads: current lookup; historical tick near/far from checkpoint; 10/100-hop ancestry;
   rejected transfer; forcing/thermal/mana cross-domain ancestry; target early in WL; repeated query
   after evidence eviction; global descendant search. Include cold replay and cached page costs,
   cancellation and worker memory admission.
8. Observer controls: headless; idle; normal summary + one visible chunk raster per tick; heavy
   inspection with one replay worker and up to 32 bounded query pages/tick. Include wire encoding;
   browser paint is a separately labeled UI measure, not part of headless acceptance.
9. Startup-age test uses real WL and fixed selected-checkpoint copies with different older archives.
   For identical current state and zero tail, assert bytes read and rows visited do not grow with
   old history. A synthetic header-only history is an additional structural test, not the main proof.
10. Regression comparison uses the same executor/recipe and exact source baselines. Require root
    equality within each semantics version, mapped typed-state equality across V9/V10, and rejection
    of any faster run with wrong residual, input coverage, activity or witness availability.

### Engineering acceptance budgets

Reference: local/reference-class Ryzen 9 7950X3D, 64 GB RAM, release Rust, real local NVMe filesystem,
strict numerical execution. Use at most 16 physical cores for the primary parallel row and report
affinity. Include all production journaling, hashing, periodic checkpoints and final reads described
above. These are chosen usability/scaling gates, not numbers inferred from old timings.

| Gate | Requirement |
| --- | --- |
| W9 full 100 ticks | <=3.0 s median; per-tick p95 <=30 ms; no wrong numeric/witness result |
| W9 final Save | p95 <=0.5 s |
| W9 clean saved-head open | p95 <=1.0 s, zero older journal payload reads |
| W9 archive after 100 ticks | <=64 MiB all world files including genesis, checkpoints, catalog, journal and default evidence cache; shared executor package reported separately |
| W9 after 1,000 ticks | <=128 MiB world archive; exact continuation and historical coverage; no hidden deleted checkpoint data |
| W9 compact journal | <=64 KiB/tick, excluding actual external input payloads and checkpoint pages; zero eager witness rows/bytes in production |
| No-observer hot history | Zero mandatory detailed event/evidence storage; bounded execution origins and state are included in current-state memory, not called “free history” |
| Same-current-state startup versus old age | p95 ratio <=1.25 from 100 to 10,000 prior ticks and invariant old-history read counters; record confidence interval and filesystem noise |
| W1M fully active 16-core | Per-tick p95 <=1.0 s over >=64 ticks; exact roots/residuals; primary single-worker p95 <=4.0 s |
| W1M working memory | Peak <=4 GiB for live simulation excluding an explicitly separate admitted replay clone; steady continuation+numeric workspace <=1 KiB/hydro cell plus measured non-hydro-domain state |
| Growth shape W81→W256→W1M | No history-age loop; normalized single-worker time per active cell+face <=2x W81, with actual activity and edge counts reported |
| Parallel gain | W1M end-to-end median <=0.5x exact single-worker median on 16 physical cores |
| W9 normal observer | <=5% median throughput overhead; identical authoritative roots |
| W9 heavy inspection | <=20% median throughput overhead, bounded queue/cache/memory and cancellation; roots unchanged |
| Cached historical page | p95 <=50 ms for defined bounded page |
| Cold W9 one-interval historical query | p95 <=3 s complete first requested local witness page, including <=64 replay ticks; older multi-interval ancestry reports progress/Partial honestly |
| Query acceptance/cancellation | Job acknowledgment <=50 ms; cancellation observed within <=100 ms of a safe slice boundary on W9; no live runtime-lock stall |
| W0/WA | No >10% end-to-end regression against same-hardware P0 control unless measured added correctness work is explicitly accepted; all continuation/Explanation guarantees retained |

Do not add a universal W1M historical-query latency target: whole-world replay of 64 one-second
ticks can cost roughly a minute, which is a budget calculation, not a measurement. P10 must report
actual scoped/full fallback and work counts. Optional workload-specific smaller checkpoint intervals
may improve that tradeoff with their **measured** extra storage; they cannot change canonical
trajectory/commit identity. Report settings and both costs.

Regression CI has deterministic structural budgets (no history scans/NoAudit witness emission,
bounded allocations, correct roots) on every PR. Timing budgets run on controlled reference hardware
with stored raw artifacts; noisy shared runners report diagnostics rather than falsely passing a
reference threshold. Flag >10% median regression with a clustered 95% interval excluding no change,
and hard-fail the explicit usability budgets on reference runs. Do not accept “no significant
regression” as proof of an absolute gate when sample size is inadequate.

### Storage and replay cost model

Let `N` be current active physical state size, `A` actual numeric work/tick, `J` compact obligations,
`U` external input bytes, `T` elapsed ticks, `K` checkpoint interval, `D_k` changed checkpoint pages,
and `Q` materialized query evidence. Approximate complexity, not measured constants:

```text
tick:       O(A + changed_page_hash_bytes + J + U), independent of prior T
live RAM:   O(N + numeric_workspace + bounded publication/checkpoint queues)
archive:    O(genesis + T*(J+U) + sum_k D_k + explicitly pinned Q)
head open:  O(selected_checkpoint_state + bounded_tail_replay + log checkpoint_count)
query:      O(required_replay_work + requested_witnesses + dependency_closure)
full scrub: O(all reachable archive bytes)
```

For fully dynamic N, checkpoint storage is still `O(N*T/K)` and hashing may remain O(N) per tick.
Lossless compression/deduplication is workload-dependent, not a constant-size guarantee. A page
root per partition/tick is intentionally O(partitions*T); it is compact verification metadata,
not zero information. If future workloads are input-heavy, journal volume follows those actual
inputs. Keep these terms visible in benchmark reports and planning for long world histories.

## Determinism impact

V9 semantics and identities stay V9. V10 changes identities deliberately while preserving mapped
numeric and subjective execution under the same accepted physical recipe. Query selection, cache
hits, compression, checkpoint interval, fsync groups, observer locale and thread scheduling cannot
change V10 physical/continuation/commit roots. Explicit RNG algorithms/seed packing/distributions
and stable execution ordering replace incidental library/registration dependence.

Cross-platform equality is claimed only for tested executor compatibility targets. Integer
hydrology/thermal/mana port must remain bit-exact. Floating cognitive/perceptual operations keep
fixed evaluation order and canonical bit serialization; do not enable fast-math/reassociation or
change NaN/zero semantics without a new numerical schema and tests. Unknown required kernels,
rules, inputs, parameters or pages fail closed. Trace renderer changes do not become physics.

## Memory impact

Remove mandatory hot historical DAG overlays, retained detailed receipt windows, full-frame read
caches from new-world execution, repeated snapshot bytes and per-event object graphs. Replace them
with current origin addresses, contiguous numeric buffers, dirty-page hashes, one bounded writer,
one bounded pinned checkpoint generation and admitted replay state. Addresses may be larger than
old u64 trace IDs; measure the actual increase. Dense immutable substrate and shared pages reduce
other duplication. Never equate a 4 MiB causal cache cap with a cap on total working memory.

Replay may need a second world's current state. Admit it against an explicit memory budget before
starting; queue/fail with a typed resource result rather than swapping uncontrollably. OS RSS,
copy-on-write pages, cache/index files and allocator high-water marks are reported separately.

## Observer impact

Current summary/raster polling reads cached bounded views over immutable committed roots. A history
request may start an asynchronous reconstruction job with progress and availability. Event
references and identity fields need deliberate protocol/read-model versioning, capability
negotiation and generated bindings. Old views do not fabricate u64 IDs. No observer action changes
activation, physics or the main checkpoint policy. Pinning/exporting evidence is an operational
storage action, not a cause in the world.

## Explanation impact

Historical claims gain exact replay witnesses rather than requiring every receipt to have been
stored during simulation. Preserve typed values, rejected/unmet demand, comparison context,
confidence, causal and subjective-time boundaries. Claims identify their verified execution and
coverage frontier. Unsupported executors, missing legacy evidence and exhausted query budgets
remain distinct. Cryptographic agreement alone cannot upgrade a claim; actual typed supporting
witnesses must have been reconstructed and verified. Optional LLM surface realization stays gated.

## Persistence impact

V10 is an explicit incompatible archive generation with new commit identities and versioned
continuation pages. Multi-object atomicity replaces one-tick/one-frame limits. Current-only open and
full historical scrub have distinct advertised guarantees. Supported historical executors, complete
inputs and reachable checkpoint pages are required archival assets. SQLite remains a small
transactional root catalog, not the event database. Legacy prefixes are retained under proofs;
neither routine open nor migration deletes unrelated or original files.

## Cross-domain effects

All integrated systems share the same continuation/commit boundary. Their true cross-domain inputs
and origin propagation are explicit; numerical parallelism starts inside operators and preserves
phase order. Scoped replay follows those dependencies, including nonlocal ones. Future climate,
ecology, language or institutions must register continuation pages, input/read sets, kernel and audit
schemas, conservation where applicable and old-executor support before joining production replay.
This framework supports those domains without fabricating their implementation or maturity today.

## Risks

| Risk | Required mitigation / fail condition |
| --- | --- |
| Hidden future-influencing history or omitted state | Complete field/use inventory, panic-on-history-read test, arbitrary-frontier advancement comparison; no removal until typed replacement is proved |
| Audit tap drifts from numerical semantics | Same operator execution, immutable tap inputs, FullAudit/SelectedAudit equivalence and independent physical oracles |
| Conserved totals hide wrong routing/rounding | Substage typed-state comparisons, limiter/competition/tie cases, per-cell feasibility and exact original face policy |
| New addresses change execution ordering | Stable subject registry, explicit rank/ordinal rules, no hash collision identities; mapped legacy tests and thread/order stress |
| Checkpoint corruption is accepted because hashes match | Typed constructor/cross-page validation in addition to hashes; physically invalid rehashed controls |
| “Fast open” silently promises an audited whole archive | Separate current validity/coverage/scrub status; corrupt old/current cases and UI/API semantics tested |
| Engine updates make lazy history unrecoverable | Immutable execution recipes, retained registered executor semantics and old-world tests; reject unsupported engines, never replay with latest rules |
| Query workload duplicates simulation memory/CPU without limit | One admitted replay worker, bounded evidence workspace/cache, job deduplication, cancellation and live throughput interference gates |
| Full-world replay expensive at large scale | Bounded interval, explicit asynchronous budgets, certified dependency closure and measured checkpoint tradeoffs; no universal query latency promise |
| Checkpoint storage still grows too fast | Separate immutable/dynamic pages, dedup/compression, measured bytes per checkpoint; report O(N*T/K), no silent historical thinning |
| Timed writer or checkpoint falls behind | Bounded queues/backpressure, explicit durable/logical frontiers, failure tests; no hidden asynchronous debt |
| Parallel speedup absent | Profile bandwidth/reduction costs and require full-flow crossover; do not count CPU occupancy as success |
| Legacy upgrade loses prior causal coverage | Preserve source/prefix, explicit proof and tagged references; no “complete” claim for missing legacy typed evidence |
| Scope expands into a new physical model | Preserve accepted numeric recipes; AMR/GPU/distributed work requires separate evidence/decision, not a workaround for missed gates |

## Documentation changes

During this research task: create this proposal and add its Draft Plans index entry only.

During accepted implementation:

- P1 updates invariant wording and the explicitly superseded RFC/ADR scopes, recording the
  reconstruction contract rather than pretending eager storage was always optional.
- P2/P7 update actual execution/hydrology/provenance descriptions as behavior changes.
- P3/P4 document page/journal schemas, durability, checkpoint/open/scrub distinctions and upgrade
  matrices with executable examples.
- P5/P6 document Explanation coverage, scoped references, async query API, protocol negotiation,
  legacy prefixes and supported executor lifecycle.
- P11 updates benchmarks, performance architecture, CHANGELOG, roadmap, maturity matrix and plan
  status **only to the measured result**. Historical Foundation and completed-plan evidence remains
  historical, with links to superseding current contracts rather than rewritten measurements.

Known stale sources recorded, not treated as authoritative implementation facts: the maturity
matrix still describes an eight-phase runtime and open thermal receipt growth after schema 9; it
also records earlier hydrology digest/bootstrap scope. Current `Phase::ALL`, digest inventory and
code prevail. P1/P11 must reconcile those exact entries without inventing new domain maturity.

## TODO changes

No TODO status is changed by this draft. On acceptance, attach this plan to TODO-PERF-004 and replace
its old “every canonical record/digest unchanged” acceptance wording with the explicit V9/V10
preservation contract. Do not leave contradictory acceptance criteria in the backlog.

Use plan wave IDs for subordinate work rather than inventing a dozen new backlog items. Carry
TODO-PERF-003's reference/regression evidence into P11 without closing unmeasured workloads.
Address TODO-HYDRO-003's modularity in the necessary kernel split and TODO-HYDRO-004's reproducible
fine/coarse benchmark configuration only to the actual implemented scope. Neither is automatically
closed by deleting provenance nodes. GPU TODOs remain deferred. New physical-resolution research is
a future proposal, not a claimed completion of hydrology depth.

## Decision log

- **2026-10-24 D1:** Replace mandatory detailed-event persistence with complete continuation,
  input/commit journaling and verified on-demand materialization. Event compression or a faster
  event database alone cannot remove the measured representation amplification.
- **D2:** Preserve goals and typed physical behavior; version event identities, evidence and history
  digest deliberately. The direct task authorizes proposing these architectural changes; existing
  accepted contracts are unchanged until P1 acceptance.
- **D3:** Retain online physical feasibility/conservation. Deferring diagnostic witnesses does not
  defer checking whether water/energy was created or a capacity was violated.
- **D4:** Use stable event addresses and typed continuation origins; forbid execution-time historical
  graph queries. An event-address scheme independent of trace materialization is a prerequisite,
  not an optional later optimization.
- **D5:** Use paged content-addressed continuation and a small SQLite/FULL visibility catalog.
  Preserve transactional durability while removing per-event SQL rows and monolithic world caps.
- **D6:** Default to 64-tick historical checkpoints; store all reachable history. Separate fixed
  replay distance from storage growth and optional workload-specific operational settings.
- **D7:** Separate verified current-state startup from complete archive scrub. This explicitly
  changes the eager ancient-corruption detection guarantee rather than silently weakening it.
- **D8:** Whole-world replay is the initial correctness reference; scope reduction requires proven
  dependency closure. Long-range/global effects override a geometric neighborhood shortcut.
- **D9:** Keep physical equations and current resolution trajectories exact during this program.
  Dense layout, audit separation and exact parallelism precede any new approximate physical model.
- **D10:** Preserve V9 history through an explicit legacy prefix and proofs. Fresh V10 results do
  not authorize deleting the original 8.3 GiB bundle or pretending its IDs/digests are V10.
- **D11:** Retain historical executor semantics and explicit RNG/distribution versions. Seeds and
  schema decoders alone cannot guarantee future replay.
- **D12:** Performance budgets are normative proposed usability gates, not forecasts. Component CPU
  shares, numeric-kernel cost and attainable speedups remain to be measured in P0/P11.
- **D13:** No implementation, long rerun, source instrumentation, dependency installation, Git
  checkpoint or PR was performed in the planning task. Only read-only source/archive inspection,
  external primary-source research and documentation authoring were authorized here.

- **2026-11-15 D14:** Execute in dependency order under the maintainer's new instruction. Keep
  legacy arithmetic, identities and persistence contracts unchanged during P0. Diagnostic timers
  are opt-in, thread-local and downstream only; process CPU/heap/RSS are measured by the harness.
  Counted allocator controls retain the allocator wrapper and therefore measure timer overhead,
  not the allocator wrapper's overhead. Missing measurements remain explicit P0 work.

- **2026-11-15 D15:** Capture substage and persisted-continuation oracles downstream of the unchanged
  legacy implementation. Preserve its newly exposed heterogeneous coarse-forcing rejection as a
  negative oracle/TODO-HYDRO-005, not accepted V10 semantics; P1 must resolve that distinction.
  Bounded oracle envelopes require matching history and do not settle P1's exhaustive inventory.
- **2026-11-15 D16:** Add a true System-allocator control alongside counted controls. Diagnostic
  report schema 2 explicitly permits unavailable allocation metrics as null and records allocator
  identity; no authoritative schema changes. Three short interleaved samples per mode establish
  reproducible measurements, not a statistically justified overhead percentage or P0 closure.

- **2026-12-28 D17:** Count SQL statements and returned rows with SQLite's `trace_v2` hook on both
  catalog connections (rusqlite `trace` feature, no new dependency), and digests at each production
  site with a source-scan test for completeness. The hook is registered in every build; the disabled
  hooks together appear to cost about 1-3% on wet9. Gating them behind a build feature is left open.
- **2026-12-28 D18:** Clone/copy attribution means named deliberate deep copies plus heap bytes per
  span, not interception of every `memcpy`. Unexplained time is the exclusive time of the container
  spans divided by stage wall time, and applies to every stage, including bootstrap and teardown.

- **2026-12-28 D19:** Hydrology's V10 operation identifiers are its V9 process kinds, in three
  microstages per substage; event kinds cannot order it (recorded edges run cell change to edge
  transfer and edge transfer to edge transfer within one substage). Producers that commit one event
  at a time (genesis, actor action, lifecycle) give all operations one rank and order by ordinal.
- **2026-12-28 D20:** The mana anchor's ancestry walk is replaced, in specification, by an anchor
  epoch carried on continuation causal references. Perception assigns acquisition identifiers in
  trace order, so V10 ordinals must preserve V9 proposal-key order where identities can meet.
- **2026-12-28 D21:** The page tree is a path-compressed radix-16 tree over big-endian keys with
  length-framed preimages; the from-scratch computation is the definition.
- **2026-12-28 D22:** V10 preserves V9's rejection of the heterogeneous coarse-forcing input
  (resolves the question D15 left to P1). The numerics remain TODO-HYDRO-005.
- **2026-12-28 D23:** RFC-PERSIST-003 and ADR-007 are filed as Proposed. Invariants and accepted
  RFCs are not edited until the maintainer accepts them.
- **2026-12-28 D24:** The maintainer accepts RFC-PERSIST-003 and ADR-007, including D22, and moves
  cache-policy root invariance and unsupported-major controls from P1's gate to P3/P4.
- **2026-12-28 D25:** P2 runs in five waves: P2a hydrology behind a witness boundary (domain);
  P2b thermal; P2c the other domains and the typed replacements for the three history reads;
  P2d the V10 runtime path without history, compared with V9; P2e `advance_tick`, read-model
  caching and ownership-moving staging.
- **2026-12-28 D26:** The hydrology tap is a type-level switch, witnessed or not, over one
  implementation. A query-scoped tap (P5) can widen the switch to a selection by carrier.
- **2026-12-28 D27:** The numeric tick does not enforce the per-event cause and effect limits, which
  bound how V9 writes an event and not what water does. A tick V9 refuses only for an event's width
  would run. The transfer limit and every numeric refusal are kept.
- **2026-12-28 D28:** The maintainer chooses how V10 holds causal references in memory: `TraceId`
  stays as a run-local handle, and continuation state owns a table from handle to event address and
  mana anchor epoch, with unused entries collected. Handles are issued in commit order and never
  persisted or hashed. Rejected: carrying the 32-byte address in every domain type.
- **2026-12-28 D29:** The maintainer delegates technical decisions on this plan to the executor and
  asks for it to run to completion without pausing between stages. Each such decision is recorded
  here. Publishing (push, pull request) is not delegated, and neither is a change to what the
  simulation models: V9's physical behaviour is preserved and its oddities are recorded.
- **2026-12-28 D30:** A numeric tick commits thermal and hydrology events to the handle table without
  parents. Those events cite only each other and genesis, which no mana anchor is, so anchor descent
  cannot run through them. Unit tests check this closure wherever they check the table.
- **2026-12-29 D31:** An address is derived at commit from the proposal alone. Only hydrology's
  anchoring carriers (cells, edges, resolution chunks) take a counted subject number; every other
  event has subject 0 and is told apart by its ordinal within (tick, producer, operation, substage,
  subject), in proposal-key order. A dense tick can then name its events without the others.
- **2026-12-29 D32:** A V10 session is `Runtime::new_continuation(config, AuditTap)`: the V9 genesis,
  then ticks through one ledger. It is experimental and not persisted until P3 and P4. With full
  audit its record store is unbounded, because nothing publishes it; P5 bounds it. The experiment
  source receipt folds the event's address, not its number, into its fingerprint.

### D33 — Handle order is not part of a run's identity (2026-12-29)

A witnessed hydrology batch numbers its events parents first, and aggregation events take numbers
of their own. The unaudited path has neither parents nor aggregation events and numbers in key
order. Measured on the one-chunk wet benchmark after four ticks, the two orders disagree, while
every value and every address agrees. So a V10 `TraceId` supports equality only. Ordering by it is
defined inside one flat batch, where all modes use proposal-key order; the thermal latest-reservoir
and mana first-descendant choices rely on exactly that. Persisted forms and roots (P3, P4) order by
address. A fixed handle order across taps was rejected because it would require the dense path to
reconstruct the parent graph it exists to avoid.

### D34 — What P2 leaves to later stages (2026-12-29)

P2 closes on its execution boundary: a V10 session commits ticks without V9 history, and without
audit it builds no evidence. These parts of its text are not done and move with their dependency:

- Read-model caching by continuation root, and any V10 read model or export at all, wait for roots
  (P3) and versioned formats (P6). Until then a V10 session refuses them.
- Extraction of future-influencing origins from a saved V10 state waits for a V10 save (P3, P4). The
  comparison tests destructure every continuation field, which is the list a save must cover.
- Ownership-moving page replacements are P3. Reusable numeric workspaces are P7.
- "No per-cell event allocations" is met for evidence only. A changed value still allocates a
  proposal key and a handle entry until P3 and P7 replace them.
- `SelectedAudit` has no consumer before P5 and is not built.

### D35 — V10 pages are V9 sections with address references (2026-12-29)

A continuation page set is the V9 sections of the state without history, evidence or telemetry,
each prefixed by a dictionary of the event addresses it refers to; inside the section a reference is
an index into that dictionary. Alternatives were new per-field codecs, which would duplicate every
domain codec, and 30-byte addresses written inline, which would fork them. The bytes do not depend
on handle numbering, so the root is the same under both audit taps and after a resume.

Importing V10 pages cannot verify what a referenced event changed: there are no records. It runs
the checks that need none (constructors, configuration and topology agreement, counters, bootstrap
plan, event kinds read from addresses), requires the pages to be exactly what the loaded state
writes, and leaves record checks to replay (P5). Thermal aggregate conservation against receipts is
likewise unavailable until the journal carries compact obligations (P4). This is a weaker trust
boundary than V9 import and is stated as such.

### D36 — the V10 forcing-input fingerprint does not cover the origin's trace ID (2026-12-29)

`forcing_settlement_fingerprint` hashed each allocation's `origin.raw()`, and the result is stored in
the cell state. D33 established that a V10 handle is not identity but missed this use: a session
resumed from genesis pages numbered the origins differently and saved different bytes at tick 3 than
an uninterrupted run (water was equal). V9 keeps the fingerprint byte for byte. V10 uses a separate
domain (`causafera.hydrology.forcing-input.v2`) without the origin; `(scheduled_tick, forcing_id)`,
which the fingerprint covers, already names the record. Hashing the origin's `EventAddressV1` was
rejected: it adds a table lookup inside the solver for no extra information.

The same class of defect remains in V10 audit output: coarse witness fingerprints hash trace IDs
(`write_reference` in `runtime/src/hydrology_events.rs`). They enter no state today. Before compact
audit digests are committed to the journal (P4) or compared across resumes (P5), they must name
addresses.

### D37 — witnesses name events by address and hash no handle (2026-12-29)

A witnessed V10 tick records, per event, its address, phase, kind, causes as addresses and effects.
V9 aggregation events are replaced by their causes, as P5 requires ("aggregation nodes become cause
sets"). The coarse input fingerprint hashes existing causes as sorted `EventAddressV1` values in V10
(closing the second use of D36); V9 bytes are unchanged. A witnessed tick starts with no retained
evidence and aggregation node number 1, and restores both afterwards: otherwise its targets depend
on how many ticks had been witnessed before, and the next unwitnessed tick refuses the retained batch
sequence.

### D38 — P4 closes without input admission; P7 closes on its hydrology acceptance (2026-12-29)

No session accepts external input, so admission, ordering and deduplication would have no caller and
nothing but invented inputs to test them. They are written with the first producer of such input.
Every commit records the empty batch and `require_applicable` refuses any other, so a later producer
cannot slip inputs past them. P5, P6 and P8 read P4 as met.

P7's acceptance speaks of the numeric hydrology path and is met. Two items of its text are not done:
a tick builds its output anew instead of into a second set of buffers, which costs no page faults
worth counting (about 27 a tick on the timing runs), and the mana and thermal paths still allocate as
they did. Those two are now most of a tick's allocations, and mana is about 0.74 ms of a 13 ms wet
9-chunk tick. They are taken up if a later profile makes them hot.

### D39 — Part of P9 is taken before P8 (2026-12-29)

P8 is accepted on a large world, and a V10 session could not run one: past about 33 wet chunks a tick
proposes more transfers than the legacy bound of 262144 allows. That bound belongs to the receipts a
legacy history persists. A V10 session persists none, so its bound is sixteen transfers for each cell
of the largest admitted world. The other P9 items (region recipes, the raised chunk and cell limits,
wake-up certificates) stay in P9.

### D40 — V10 numbers synthetic nodes within a tick (2026-12-29)

A coarse process event targets a synthetic node, and V9 numbers nodes once across a history. A
witnessed tick starts at one (D37), so its targets and the fingerprints over them differed from
what a full audit of the same run recorded. A V10 batch now starts at one whether or not it is
witnessed, as its addresses do; V9 keeps its running number. Node numbers are evidence only: no
page, root or later tick reads them.

### D41 — an upgrade keeps V9 numbers and names them by a legacy producer (2026-12-29)

The upgraded handle table holds the V9 trace numbers themselves (`restore_sparse`), so the state is
carried over without rewriting one reference. Pages hold addresses, so a legacy reference is an
address of producer `LEGACY_PRODUCER_ID` carrying the V9 tick, kind and trace number, not the RFC's
tagged `CausalRef`: one reference form in pages instead of two. The producer is outside the ordering
registry, so the registry digest and existing V10 histories are unchanged. No prefix-block manifest
is built: opening a V10 history reads nothing of the bundle, and only the bundle answers for what it
recorded. The source is copied before it is opened, because opening a bundle may write it.

### D42 — a rectangle is a V10 recipe with its own section major (2026-12-29)

`ActiveChunkShape::Rectangle` names a block of chunks by its least corner, width and height, up to
1024 chunks and 2^20 chunks from the origin. Its recipe section is major 8; `Line` and `Area` keep
major 7 and their bytes, so existing histories and world fingerprints do not move. No legacy format
records a rectangle, so `Runtime::new` refuses one and V9 bundle creation with it. The hydrology
chunk, cell and edge bounds and the bootstrap stage target bound were raised to hold 32 by 32 chunks;
they are allocation bounds under the same limits schema, and a legacy world cannot exceed 81 chunks.
The genesis check that a world fits a V9 snapshot is skipped for a rectangle only.

### D43 — the zero-state certificate is read from the pass it serves (2026-12-29)

A dry donor is still asked for water: routing demands come from head differences, and the witnessed
tick records each as a refused transfer that counts against the transfer limit. So nothing is
skipped where witnesses are kept, and the witnessed path is the dense reference. Without witnesses,
a demand of an empty donor on a neighbour is counted and not listed, and a coarse block with nothing
in its source bucket is not evaluated. Both are read from the frozen state of that very pass. No
dormant flag is stored, so there is no wake-up list to keep or to miss: water that arrives is seen by
the next pass. Demands through exterior faces are still listed; there are only a perimeter of them.

Refused and not taken: a whole-chunk skip of face evaluation. It would have to know how many
demands it left out, which needs the faces or a cached count with its own invalidation.
### D44 — a large V10 world starts with up to eight field workers (2026-12-29)

P8 disables parallel execution by default unless it gives 2x on 16 cores. P8d measures 2.37x on
8 workers, and nothing called `set_field_workers`, the command line included, so the gain reached
no one. A V10 session of 16 resident chunks or more now starts with as many field workers as the
machine runs at once, at most 8, both new and resumed (`field_workers.rs`). Smaller worlds have
nothing to cut apart and keep one. No result depends on the number. A machine that refuses the
threads computes on the calling one. 8 rather than 16: the second eight bought 9% on the median and
took the peak over the memory limit.
### D45 — the per-cell memory clause is not met and is not pursued here (2026-12-29)

The W1M working-memory row asks for two things. Peak under 4 GiB holds on 8 workers (3.67 GiB).
Steady continuation and numeric workspace of at most 1 KiB per hydrology cell does not: on 16x16
wet chunks the live heap after 16 and after 24 ticks is 2,960 B per cell, 712 B of them there after
bootstrap, and the peak within a tick is 4,691 B
([heap probe](../docs/performance/evidence/performance-redesign/p8d-scale/heap_probe.txt)). The
largest holder is the handle table, 448 MiB of capacity: it is collected when it passes four times
what was named, about 3.5 handles per cell, and reaches about 16 per cell between collections. The
resolution plan's constitutive keys take 64 MiB and conveyance edges 31 MiB.

Collecting sooner and reserving less would shrink the table at the cost of tick time, and would not
reach the limit: 712 B of state, the named handles alone, the plan and the carrier registry already
pass 1 KiB. Meeting it needs the trace of a value kept with the value instead of in a handle table,
and carrier numbers computed instead of registered. Both change how V10 names events, so they are a
format decision of their own and are not made as a tuning step. The row stays unmet and this plan is
not completed while it does.

### D46 — V10 reproduces which transfers V9 names (2026-12-29)

A V10 water explanation picks the same first page of transfers as V9, including past 256 transfers,
where V9's little-endian evidence key makes the page indices 0, 256, 512 and so on rather than
0–63. Rejected: taking the first 64 in execution order for V10 only. It reads better, but the two
formats would then explain one world differently, and which transfers a report names would have
changed without a version saying so.

### D47 — three P5 items wait for what they would be about (2026-12-30)

Job deduplication, branch-prefix coverage and subjective-time queries are not implemented, and are
not implemented ahead of need. A session has one owner and keeps replayed ticks, so a repeated
question is answered from memory and two identical ones cannot run at once unless the owner starts
two jobs; deduplication belongs to a query service with several clients, which does not exist. A V10
history takes no external input (D38), so two copies of one cannot diverge and there is no branch to
compare. No query takes a subjective time, in V9 or V10. P5 stays unchecked for the three; each is
reopened with its producer.

### D48 — explanations hold the session while they run (2026-12-30)

P6 asks that replay and Explanation jobs proceed without the runtime lock. A replay is a job that
runs beside a ticking session. An explanation query never holds the runtime state lock while it
replays, but it borrows the session, so the owner cannot tick until it answers. A job form needs the
query to read the journal on its own, over as much history as it walks, and no host would use it:
the command line has no explanation command and the desktop runs V9. It is owed to the first host
that ticks and explains at once. P6 stays unchecked for it.

### D49 — the physical root is computed from the state, not from value pages (2026-12-30)

Section D defines `PhysicalRoot` over physical-value pages and puts per-domain roots in the commit.
Only hydrology has value pages; giving the other domains them would change the page format to hold
what nothing else reads. So each domain's root is hashed from the state when asked (85 ms on the
million-cell world, one run), and the commit does not carry it: replaying to a commit gives it.

What is physical: terrain; water in cells and conveyances, the substrate and the grid's boundaries;
thermal energy and reservoirs; mana intensity; observed patterns without their causes; surface
condition, wear, gate and retained heat; actor bodies, sensors and objects; aggregate people and the
matter they took and gave. Left out: the recipe, pending work, subjective state, resolution,
numbering, counters of events and every event reference. The V9 physical digest mixes event numbers
in, so the two are different definitions and only the new one is comparable across formats.

### D50 — V10 does not become the default yet (2026-12-30)

P11 allows the switch after all preservation and W9 gates pass. The W9 gates pass (see the P11
campaign). Preservation is not complete: the long-run laboratory (`lab`) and the desktop observer
run V9 only, and explanation queries have no job form (D48). Changing what `run` and `save` create
would also change the bundle format a user's next resume expects. So V9 stays the default of those
commands and V10 stays behind `create`. The switch is its own change, with the laboratory on V10
first.

### D51 — the million-cell tick gate is read after warm-up (2026-12-30)

The measurement protocol, item 2, says to warm up code and data explicitly while retaining the
pre-warm-up history age, and asks for the exact cold-start interval only of W9. Earlier entries
here counted the first 64 ticks against the W1M gate, which is stricter than the protocol, and
reported the gate as not met. It is read on ticks after the first 64. The young-world figures stay
reported beside it: p95 1.29 to 1.30 s for ticks 1 to 64 in the final campaign.

### D52 — the laboratory runs V10 with every record kept (2026-12-30)

The laboratory cites events and compares histories, so it needs records. A V10 session does not feed
the V9 history coordinator: its digest, head and event count stay at genesis. With
`AuditTap::Full` the records themselves are kept and numbered as V9 numbers them, so the checkpoint
takes the head, the count and the history digest from them, folding only the records committed since
the previous checkpoint. The physical identity is the physical root, which a V9 and a V10 session of
one world share, and the experiment identity is the continuation root. The records are unbounded in
memory, as they are for every audited V10 session (P5 owns that).

The recovery analysis still measures distance between digest bytes, which the invariants rule out.
That predates this plan, stays under its own backlog item and is not changed here; only the bytes it
is fed differ.

### D53 — the desktop observer runs V10 (2026-12-30)

The desktop session is a `DurableSession` whose journal lives in a temporary directory removed with
the session. Choices made:

- An unaudited session keeps no evidence, so the last tick of each advance runs witnessed
  (`advance_tick_observed`) and the views show what it moved. The other ticks pay nothing.
- The interface names events by address, packed into one integer for comparison. It has no event
  count and no V9 digests, because V10 has neither; the continuation root is shown.
- The surface-loop explanation first replayed its window, which took 49 s at tick 64 (release, seed
  7). A session that founded its world still holds that window, so it answers from it, and it is then
  V9's window exactly, past one span too, unless one observed tick records more than a window by
  itself. Only a resumed session replays. For this, a collection of
  handles keeps all the windows name, and joining an observed tick to them drops entries by the rule
  the recording does.
- Desktop commands share one mutex, so this host never ticks and explains at once. D48 stands: the
  job form is still owed to the first host that does. Explanations take up to 2 s here, which the
  interface waits for.

### D54 — V10 is the default of `run` and `save` (2026-12-30)

D50 held the switch for the laboratory, the desktop observer and the job form of explanations. The
first two run V10 (D52, D53). No host ticks and explains at once, and the command line prints no
explanation in either format, so D48 does not hold anything a user of `run` or `save` had. The W9
gates pass. `--history-format v9` keeps legacy create and resume for compatibility tests.

What a user of the default loses against V9, stated rather than matched: the count of traces (V10
numbers events by address), the report of ticks a crash lost (an uncommitted tick leaves nothing in
the journal) and running event counts across a save (they are telemetry, outside the continuation
state). The unmet per-cell memory clause (D45) is a size, not a preservation or a W9 gate, and does
not hold the switch.

### D55 — the per-cell memory clause is met without a format change (2026-12-30)

This supersedes D45, which was wrong that the limit needed one. It read the whole heap as if the
named handles cost what the table then charged for them. The table was 1,792 of 2,878 B per cell at
16 bytes of information per entry, and the plan and its cache held keys and ground that the state
already had. Changed, all of it in memory only:

- a handle is a 16-byte row in a bounded block (`causal_address/rows.rs`);
- a collection runs at three times what was named, not four;
- the resolution plan puts a key together from a cell's ground when asked, and shares that ground.

Addresses, roots, pages and the saved form are unchanged. On the million-cell world the largest live
heap after any of ticks 17 to 64 is 1,002 B per cell, 23 of which the world without water also
takes; p95 is 933 ms on 8 workers and 2,163 ms on one, peak resident 2.70 GiB
([evidence](../docs/performance/evidence/performance-redesign/d55-memory/README.md)).

### D56 — an explanation is a job with its own journal reader (2026-12-30)

Supersedes D48. Its condition, a host that ticks and explains at once, holds since D53: the desktop
runs V10, and its commands share one mutex. A job copies from the head state what its question needs
and opens the journal read-only at that head (`JournalReader`, a `Journal` that cannot append and
holds no lease). It then replays without the session. The borrowed explanation methods take a job and
run it, so there is one code path and the two cannot disagree. The founding-record explanation
replays nothing and stays a plain call. Event lookups (`event`, `parents`, `children`, ancestry) still
borrow the session: they are bounded by a budget and a cursor, the acceptance names replay and
Explanation jobs, and no host asks them of a ticking session.

### D57 — only what is replaced and never written is kept between roots (2026-12-30)

P3 asks that a changed page be hashed once per committed tick and that incremental roots equal full
ones. The pages that do not change on a ticking world are the object registry and each chunk's ground.
Both are held behind an `Arc`, so a root may take their digests over while it holds the very `Arc`
they were made from: nothing can write through it, and no invalidation has to be remembered. Every
other page is encoded and hashed each tick, once. Flags or epochs on mutable state would save more on
a dry world and could publish a wrong root when one is missed; they are not built. Saving a checkpoint
writes every page from the state and uses nothing kept.

Looking for this found that each tick copied every chunk's ground into the next field. The plan D55
says shares it kept the first copy, so the ground was held twice from the second tick on. A new field
now shares it.

### D58 — P10 closes on whole-world replay, one replay at a time (2026-12-30)

P10 accepts replaying the whole world, so no dependency certificate, partition summary or scoped
planner is built and no scoped speedup is claimed; with nothing certified there is no
under-approximation to detect. The reverse and history-search indexes its text calls optional are not
built either.

The one thing missing from its acceptance was memory admission: every replay restores a whole world,
and since D56 any number of jobs could run at once. A session and the jobs taken from it now share one
place to replay in (`historical_replay/slot.rs`), as the design's "one bounded replay worker per
world" says. A later replay waits and keeps asking its `cancel`, every 20 ms; a replay asked for from
inside another on the same thread goes ahead. The founding a resumed surface-loop explanation
rebuilds is built in that place too. A tick waited for is taken from the kept ticks, which is the
deduplication there is; ranges are not deduplicated. There is no queue object: what waits are the
caller's own threads, each holding its question and a journal reader. A visitor of `replay` must not
wait for another thread that replays the same world.

### D59 — P5 closes; three items move to the backlog (2026-12-30)

Supersedes the last paragraph of D47. P5's acceptance is met: eager and reconstructed witnesses are
equal, answers do not depend on query order, budget or cache, corruption and unsupported coverage
give no claim, and long traversals page with stated coverage. What D47 listed has no producer or
consumer, and leaving the stage open for it would not build it. Job deduplication now covers waited
ticks (D58); ranges, branch-prefix coverage and subjective-time queries are TODO-PERF-005.

### D60 — no separate simulation executor (2026-12-30)

`DurableSession` already is the single owner of a world: it holds the runtime, advances it through
`&mut self` and lends disjoint and immutable domain pages to the field workers (P8a to P8e). A
separate executor would add one thing, reading published read models while a tick runs. Today a host
that reads waits for the tick: 16 ms on the nine-chunk world, about 0.8 s on the million-cell one,
which no interactive host runs. No speed gain is expected from it and none is claimed. The rest of
P8 is done and its gate is read on 8 workers (D44, "P8d execution"); the per-cell clause D45 gave up
is met since D55. P8 closes and the executor is TODO-PERF-006.

### D61 — P9 closes on founding in memory and a fixed rectangle (2026-12-30)

Not built: streamed bootstrap, growth of a region during a world's life, and certificates beyond the
empty donor and empty block. Streaming was for memory, and founding and running the million-cell
world now peaks at 2.51 GiB against 4 GiB ("P3n execution"). Nothing grows a region; hydrology
objects are numbered densely over the whole key set, so TODO-WORLD-002 has to number them by
coordinate before it adds a chunk, and the collision-free argument of "P9b execution" covers a fixed
rectangle only. P9's text allows later certificates only with a proof, and none is claimed. The
homogeneous-substrate workload cannot be written as a recipe, since substrate follows terrain;
homogeneous groups are covered by `hydrology_resolution.rs`. P9 closes.

## Progress

- [x] Orient at clean `main` / `e0a35b9`; inspect merged PR #41 scope and implementation history.
- [x] Read source/test contracts for scheduler/RNG, tick transactions, hydrology numeric/coarse/DAG
  construction, domain evidence, history store/readers, checkpoint/open/resume, digest inventory,
  bootstrap and cross-domain runtime adapters; inspect benchmark harness methodology and evidence.
- [x] Verify original 100-tick report checksum and recipe; inspect retained bundle without opening
  it for writing; measure exact file sizes/table counts and bounded frame-kind distributions.
- [x] Identify structural causes and missing measurements separately; compare alternative storage,
  replay, execution and physical-resolution designs.
- [x] Write this self-contained proposed architecture, conflict resolution, execution waves,
  correctness oracles, failure semantics, benchmark workloads and acceptance budgets.
- [x] 2026-11-15: maintainer requests staged execution. Proposal activated; P1 contracts remain gated.
- [x] 2026-12-28: P0 attributed baseline and semantic oracles; see P0b4 below for its limits.
- [x] 2026-12-28: P1 contracts accepted and their frozen parts implemented; see "P1 execution".
- [x] P2: P2a (`74e819e`), P2b (`3a41976`), P2c1 (`f0a0f01`), P2c2 (`67c5afa`), P2c3 (`e87d71b`),
  P2d1 (`d40edfd`), P2d2 (`131367a`), P2d3 (`4d143ea`) and P2e (`0abf5ff`) complete; P2 is closed
  with the carry-overs of D34. P2f fixed unbounded handle growth (see "P2f execution"). Of D34's carry-overs: V10 read models and versioned formats came with P6, saving the origins with
  P3 and P4, page replacement and numeric workspaces with P3 and P7. `SelectedAudit` still has no
  consumer and no read model is cached by root; a host keeps the last one it asked for.
- [x] P3: P3n keeps the digests of unchanging pages and closes the stage (D57; see "P3n execution"). P3m encodes pages on the field workers and brings the durable million-cell tick under its gate after warm-up (see "P3m execution"). P3l adds per-domain physical roots (see "P3l execution", D49). P3k brings serialization scratch within 16 MiB (see "P3k execution"). (P3f, `88e29db`, paged hydrology; P3h, `ecb5f96`, one-pass reference
  resolution); page tree, page codec and V10 save/resume complete (see "P3a and P3b
  execution" and "P3c execution"); P3i compresses stored pages.
- [x] P4: P4a (`aec2da6`, commit journal), P4b (`bb01dd1`, durable V10 session), P4c (`55ba0c3`,
  crash matrix), P4d (save, open report, scrub), P4e (`2a5936f`, `GroupCommit`) and P4f (`a71dbeb`,
  per-tick write counters). Input admission moves to the first input producer (D38).
- [x] P5: closed (D59). P5i (`7067a69`) pages the witnesses of one tick (see "P5i execution"). P5h follows a whole chain of causes (see "P5h execution"), P5g keeps replayed ticks in a bounded cache (see "P5g execution"). P5f
  (`e1017b5`) made audited ticks cheaper and took the query gate readings (see "P5f execution").
  P5e streams a range of committed ticks (see "P5e execution"). P5d
  (`f5d26f0`) returns the typed evidence of a committed tick (see "P5d execution").
  P5b (`1c2ebd0`) added event, parent and child queries (see "P5b execution"). P5a (`cc47d7f`, witnesses of one committed tick) complete (see "P5a
  execution").
- [x] P7: P7a (`8ea970c`, dense lateral routing), P7b (`7c58ed4`, anchor commit without maps), P7c
  (`8c9a8e0`, kept resolution plan and terrain), P7d (conveyance without per-edge maps), P7e
  (`2e83288`, kept conveyance graph and handle order), P7f (`7d725a7`, no allocation per resident
  cell) and P7g (`c1bd548`, edges held in vectors); see "P7a execution" to "P7g execution", and D38
  for what is left.
- [x] P6: P6o makes an explanation a job (D56; see "P6o execution"). P6n adds the locale, executor and contact-to-action acceptance tests (see "P6n execution"). P6m puts the V10 explanation and the TypeScript decoders on the protocol (see "P6m execution"); P6l upgrades a segmented bundle. P6k (`a49ef08`; release suite 1391 passed, 0 failed, 6 ignored; boundary audit 6/6) adds the surface-heat and earlier-batch explanations (see "P6k execution"), which gives every V9 explanation a V10 counterpart. P6j (`31a61f9`; release suite 1388 passed, 0 failed, 6 ignored; boundary audit 6/6) adds the heat, founding and surface-loop explanations (see "P6j execution"). P6i (`40daa46`; release suite 1386 passed, 0 failed, 6 ignored; boundary audit 6/6) adds the V10 water explanation (see "P6i execution", D46). P6g adds the V10 runtime summary (see "P6g execution"). P6f (`1b7acdf`)
  adds the V10 world projection (see "P6f execution"). P6a (`a59dc62`) added the V10 command line (see "P6a execution").
- [x] P8: closed without a separate executor (D60). The million-cell gate is met on 8 workers since
  P8d (`0825dc5`, see "P8d execution"), large worlds start with them (D44), and the memory row is met
  per cell too (D55). P8a (`37b94e1`) added field workers, P8b (`1210a40`) cut the handle commit,
  P8c (`069085f`) the conveyance and block lookups; P8h stresses schedules and P8i reports processor
  time and allocation.
- [x] P9: closed (D61). P9a (`93af63e`) lifted the legacy transfer bound for V10 (D39), P9b adds
  rectangle active regions up to 32 by 32 chunks (D42), P9c the zero-state skips and activity
  counters (D43), P9d the wet, dry-front and sparse workloads.
- [x] P10: closed on whole-world replay with one replay at a time (D58). `replay_admission.rs`: a second
  replay job, explanation job and witness query wait for the first and give up when cancelled; a
  replay inside a replay does not wait for itself; a tick waited for is not replayed twice (the first
  and third failed before the change). Cache eviction is covered by
  `a_full_cache_lets_go_of_the_tick_asked_about_longest_ago`, cancellation by the history query
  tests, and the W9 inspection gates by "P11 final campaign". Full release suite 1433
  passed, 0 failed, 7 ignored; clippy and fmt clean.
- [x] P11: the laboratory runs V10 (D52). `continuation_runtime.rs` compares every checkpoint with
  a V9 run, at the command's default parameters too (1,000 ticks): physical root and activity counts
  equal. Release workspace tests 1413 passed, 0 failed, 7 ignored; fmt, clippy and `git diff
  --check` pass. The V9 default switch still waits for the desktop observer and D48.
- [x] P11: the desktop observer runs V10 (D53). Probes of the real session, release, seed 7: 512
  ticks without a refusal, about 1.8 s per 64 ticks; the surface-loop explanation at most 2.1 s at
  the ticks asked, against 49 s at tick 64 while it replayed. Release workspace tests 1418 passed,
  0 failed, 7 ignored; clippy, `fmt --check`, `git diff --check`, `pnpm lint`, `typecheck`, `build`
  and `smoke` (55 checks) pass; the six source-audit failures of this environment are unchanged.
  The V9 default of `run` and `save` is the next change.
- [x] P11: `run` and `save` make V10 histories (D54). `history_cli.rs` compares the default run
  with a kept one, a saved-and-resumed one and a V9 run of the same seed.
- [x] P11: the final campaign ran (see "P11 final campaign"); every timing, size and parallel gate
  is met, and the per-cell memory clause since D55. V10 is the default (D54).

### Execution record (2026-11-15)

- Initial HEAD `e0a35b9`; dirty input consisted only of `PLANS.md` and this untracked proposal.
  Both belong to the requested plan and are preserved/activated in the first checkpoint.
- Faithful pre-change failure: `cargo run --offline -p causafera-runtime --example simulation_cost -- --help`
  exited 101: no example target named `simulation_cost`.
- P0 is split into green checkpoints without weakening its exit gate: P0a establishes shared
  workloads, opt-in diagnostic spans/counters, bounded subprocess reporting and direct equivalence
  tests; P0b completes instrumentation, substage/continuation goldens and the attributed campaign.
  P1 is blocked until **all** P0 acceptance criteria pass. A harness checkpoint is not P0 closure.
- P0a allowlist: this plan, `PLANS.md`, `crates/causafera-core/src/{lib,cost_profile,scheduler}.rs`,
  `crates/causafera-domains/src/hydrology/evolution.rs`,
  `crates/causafera-persistence/src/{history_format,history_store,history_store_reader}.rs`,
  `crates/causafera-runtime/src/{benchmark_workloads,lib,runtime,tick_transaction,hydrology,hydrology_events,history_transaction,bundle}.rs`,
  `crates/causafera-runtime/examples/simulation_cost.rs` and `examples/simulation_cost/{allocator,runner}.rs`,
  `crates/causafera-runtime/tests/{benchmark_workloads,cost_profile_equivalence}.rs`,
  `crates/causafera-persistence/tests/history_store.rs`, `docs/development/todo-backlog.md`,
  `apps/observer/src-tauri/examples/hydrology_bench.rs`, and canonical P0 evidence/report files.
- P0a checkpoint: `58e4378` (`perf: checkpoint P0a profiling harness and wet-world evidence`).
  Staged/unstaged diffs and status inspected; 44 explicit files staged; staged whitespace check
  passed. Immediately before committing, core diagnostic tests (2) and runtime workload/harness
  tests (5) were rerun and passed. The bounded matrix began only after the checkpoint and operator authorization were recorded.
- Actual final checks (all offline Rust commands):
  - `cargo fmt --all -- --check`: pass.
  - `cargo clippy --offline -p causafera-core -p causafera-domains -p causafera-persistence -p causafera-runtime --all-targets --all-features -- -D warnings`: pass.
  - `timeout 60s cargo test --offline -p causafera-core -p causafera-domains -p causafera-persistence --all-features`:
    pass, 383 tests including doctest; one existing manual 10,000-node latency probe ignored.
  - `cargo test --offline -p causafera-runtime --lib benchmark_workloads`: pass, one test.
  - `cargo test --offline -p causafera-runtime --test benchmark_workloads --test cost_profile_equivalence --example simulation_cost`:
    pass, six tests. Exact typed hydrology/snapshot bytes match through three wet ticks including
    forcing and a fourth future-execution comparison; actual observer benchmark compiles headlessly.
  - `timeout 60s cargo test --offline -p causafera-runtime --test hydrology_legacy_compatibility`:
    pass, seven tests, unchanged scheduler/RNG/digest/section goldens and continuation.
  - `timeout 60s cargo test --offline -p causafera-runtime --test bundle_lifecycle -- --skip a_thousand_tick_bundle_resumes_to_the_uninterrupted_run`:
    pass, 13 tests, one deliberately filtered long case. Initial combined runtime invocation hit
    its 60-second timeout during the thousand-tick case; it was not reported as a pass.
  - `cargo build --offline --release -p causafera-runtime --example simulation_cost`: pass.
  - Two `simulation_cost baseline --case wet9 --ticks 3 --repetitions 1 --budget-seconds 45`
    processes, one with `--profile false`: both completed with exit 0. Raw typed projections,
    anchors and digests match at all three ticks; each saved-head reopen matches exactly with zero
    replayed/lost ticks. Full commands, raw reports, artifact checksums and measurement limits are in
    [P0a evidence](../docs/performance/evidence/performance-redesign/README.md).
  - `node tools/audit/check-entry-points.mjs`: pass (32 entry points, 22 audit tests).
  - `node tools/audit/run-source-tests.mjs`: **84 passed, six failed**. Five Task-4 tests require
    unavailable `omo`; the frozen Cargo receipt rejects the installed executable digest. Direct
    rerun of the LSP child-environment test confirms `omo is not available on PATH`. Audit tools
    and their dependency/trust rules were not modified. These environment-dependent audit failures
    remain open for final validation; they are not passes or P0 instrumentation regressions.
  - `git diff --check` and local Markdown target checks: pass before staging; rerun at checkpoint.
- Current P0 gate remains open: one diagnostic pair is not the 1/3/12-tick repeated wet/dry/vertical
  campaign; `hydrology.commit` retains >10% unclassified tick time in the measured third tick.
  Pure numeric/substage and populated full-continuation goldens, clone/all-hash/all-SQL attribution
  and allocator-wrapper overhead remain unproved. P1–P11 are not authorized to bypass this gate.
- The operator was asked before the remaining long P0 matrix: wet9/dry9/vertical1 at 1/3/12 ticks,
  three repetitions, plus wet9 timer-disabled controls (36 supervised children, <=45 seconds each,
  <=27 minutes of child budgets plus setup; owned bundles retained under `target/`). This question
  follows the supplied AGENTS.md requirement to ask before long/heavy operations. The maintainer subsequently selected “Run the full bounded matrix”; the complete bounded
  campaign is authorized. The 1,000/10,000-tick and million-cell campaigns remain gated by
  their later prerequisites and operator limits. P0b attribution and semantic
  oracles also remain unfinished; approval of the matrix does not itself complete P0.
- Approved bounded matrix completed at clean source `8a00788962634c2849f222a2d1bdf0030a54d825`:
  **36 fresh processes, 27 completed, nine timeouts, zero worker errors**; 859.087 seconds summed
  subprocess/setup time. All wet9 12-tick processes timed out during ticking after six/seven complete
  tick-oracle records; all dry9 12-tick processes recorded 12 ticks then timed out during open.
  Vertical 12-tick processes all completed. No longer or larger run was attempted.
- Matrix verification passed: exact case/mode/repetition coverage; all **160** complete tick-oracle
  records (31 distinct case/tick projections) matched across comparable horizons/repetitions/timer
  modes; zero residuals, genuinely dry controls, expected cell counts, and exact saved-head reopen
  for every completed process. Nested exclusive timings reconciled exactly with tick-root times.
- Durable [matrix evidence](../docs/performance/evidence/performance-redesign/p0-matrix-20261115/README.md)
  retains 290 exact raw files in a compressed archive, per-file checksums, all command vectors,
  metadata, an executable verification script and numerical summary. Timeout data is never labelled
  a complete sample. Matrix checkpoint `7d74435` (`perf: record complete bounded P0 baseline matrix and timeouts`); archive member/checksum, case/oracle/timer reconciliation, local link and staged whitespace checks passed. Its explicit allowlist: its six evidence files, the enclosing evidence
  README/SHA256 manifest and this canonical plan; no Rust changes. Hash recorded here before the next implementation wave.
- P0 profiling closure and semantic-oracle requirements remain open after the matrix. This does
  not authorize starting P1. Timers still mix numeric and witness work in legacy substages, and
  full continuation/actor/substage goldens and missing attribution counters require P0b work.
- Full workspace/frontend/xtask suites were not run for this measurement-only checkpoint; final
  platform acceptance and production-default changes remain P11 work.

### Research validation record

- Read-only archive counts completed for frames, checkpoints, generations and five large tables;
  subsequent all-schema grouping interrupted at its 15-second budget. No complete grouping result
  or runtime profile is claimed. An initial sample lookup incorrectly assumed generation==tick;
  rerunning by ordered frame ordinal produced the verified framing/count results above.
- Bounded frame inspection parsed tick 1/10/100 length delimiters and schema/kind fields; it did
  not verify frame BLAKE3 or rerun physical simulation. The original report's integrity/replay
  statements remain historical evidence, not a new archive scrub.
- Environment discovery confirmed Ryzen 9 7950X3D, 32 logical CPUs, Rust 1.97.1, Btrfs on `/data`,
  and tmpfs on `/tmp`. Existing sampling profilers `perf`, `hyperfine` and `samply` were unavailable;
  no install, build or privileged environment change was attempted. No CPU attribution was invented.
- Final documentation checks passed: a read-only Python check verified all 24 required PLANS.md
  headings in order, P0–P11 sections, paired code fences, research arithmetic, 30 local links in this
  proposal and 25 in PLANS.md. `git diff --check` passed.
- `node tools/audit/validate-capability-audit.mjs links --paths PLANS.md` passed. The initial
  combined invocation including this proposal failed with `invalid path: unsafe path segments`:
  the repository checker rejects ordinary parent-relative Markdown links such as `../PLANS.md`
  before resolving them. The separate Python check resolves those standard relative links, proves
  each target remains inside the repository and verifies that it is a file. The checker was not
  modified and its failed invocation is not reported as a pass.
- Runtime/frontend suites and performance reruns were not run or claimed for this documentation-only
  proposal. No measured speedup, timing breakdown, new format or implemented improvement is claimed.

### Appendix: reproduce the bounded archival inspection

The source bundle is a local retained diagnostic artifact, not a repository fixture. If absent,
use the checked report/checksum and label new archive inspection unavailable; do not fabricate it.
Do not run the 100-tick reproduction automatically just to recreate this artifact.

```sh
sha256sum .omo/evidence/causal-history-storage/task-11-hydrology-100.ndjson
```

Run the following from the repository root only against a quiescent bundle with an empty WAL.
It limits SQL work to 15 seconds and opens immutable/read-only; file totals require only metadata:

```python
import pathlib, sqlite3, time

root = pathlib.Path("target/causafera-hydrology-history-1000-1587034-0")
wal = root / "catalog.sqlite-wal"
assert not wal.exists() or wal.stat().st_size == 0
db = sqlite3.connect(f"file:{root}/catalog.sqlite?mode=ro&immutable=1", uri=True)
started = time.monotonic()
db.set_progress_handler(lambda: int(time.monotonic() - started > 15), 10_000)
print("catalog_bytes", (root / "catalog.sqlite").stat().st_size)
for directory in ("segments", "checkpoints", "snapshots"):
    files = [p for p in (root / directory).iterdir() if p.is_file()]
    print(directory, len(files), sum(p.stat().st_size for p in files))
for table in ("frames", "checkpoints", "generations", "events", "evidence",
              "cause_edges", "effect_edges", "evidence_anchors"):
    try:
        print(table, db.execute(f"SELECT COUNT(*) FROM {table}").fetchone()[0])
    except sqlite3.OperationalError as error:
        print("inspection incomplete", table, str(error))
        break
db.close()
```

For frame samples, read `frames JOIN segments ORDER BY frame_ordinal`, select rows at indices
1,10,100, then read exactly each catalog `start_offset..end_offset`. Format V1 is `CFHF`, 168-byte
header, u64 record count, then u64-length-delimited records. Record prefix is tag/u16 major/u16 minor;
causal kind is at record byte 45, causal time at byte 29, evidence schema at byte 13. Validate tags,
count, bounds and final offset before reporting. Interpret kinds 42/43/44 using the current numeric
registry in `runtime/src/hydrology_events.rs`. This is a narrow reproducible counting procedure;
use the real registered decoder for any claim of integrity, schema validity or replay correctness.

### P0b attribution refinement

- Matrix evidence identifies per-record evidence lookups and an insufficiently split hydrology
  commit as targets for **measurement**, not optimization. Next green checkpoint is P0b1: split
  DAG index/validation/topological order/resolution/installation, staged evidence validation,
  runtime frame validation/append and hydrology after-state anchoring; retain exact old outputs.
- Allowlist: this plan, `crates/causafera-core/src/provenance.rs`,
  `crates/causafera-runtime/src/{history_reader,history_transaction,hydrology}.rs`, direct core and
  existing equivalence tests, `crates/causafera-persistence/src/history_store_reader.rs`,
  `crates/causafera-persistence/tests/history_store.rs`, and new canonical attribution evidence/README/checksum files.
  Full P0 semantic-oracle/attribution acceptance remains unchanged; this is not P0 closure.

- P0b1 implemented the stated diagnostic splits, including evidence COUNT lookup and successful
  per-frame index-validation SELECT/result counters. Its initially RED DAG-stage test passed
  after instrumentation. A direct two-frame catalog test measured the existing duplicate
  durable-reader validation pass; source confirmed both call sites before expected counts were
  corrected to 24 SELECT requests / 22 result rows / four frame validations. No validation or
  simulation work was optimized away.
- P0b1 final validation: core suite 64 passing tests; persistence suite 126 passing tests (one
  existing manual latency probe ignored); runtime history-reader six and history-transaction eight
  tests; exact profiling-equivalence/legacy-golden targets eight tests; focused Clippy with
  `-D warnings`, formatting and whitespace checks passed. Earlier P0a audit environment failures
  remain unresolved; full workspace/frontend validation is not claimed.
- Three <=45-second probes retained exact typed projection equality against the prior matrix:
  initial refined wet9/3 completed, final wet9/3 timed out during open after recording all three
  ticks, and final wet9/1 completed with exact save/reopen. The latter measured 1,393,323 successful
  index-validation SELECT requests / 2,170,845 result rows / 360,979,049 decoded frame bytes during
  open. These counters cover their named path, not all SQL/CPU/device activity.
- [P0b1 evidence](../docs/performance/evidence/performance-redesign/p0b1-attribution/README.md)
  retains every probe and focused test log with checksums and source/binary identities. P0b1
  checkpoint: `8bb8328` (`perf: checkpoint P0b1 DAG and evidence validation attribution`).
  Status and staged/unstaged diffs were inspected; 15 explicit paths were staged; both direct
  core DAG/counter tests and the staged whitespace check passed immediately before committing.
  P0b2 still owes numeric-substage and populated
  continuation goldens, complete missing measurement coverage and overhead/attribution closure.
  P1–P11 remain unstarted; the overall plan is not complete.

### P0b2 semantic-oracle execution

- Continue with a bounded green wave, P0b2a: read-only numerical projections of the existing
  nine hydrology substages and explicit-value goldens. The production `propose` entry point,
  arithmetic, receipts and commit path stay unchanged; the diagnostic entry point observes the
  same implementation. Projection extraction is optional and is not included in performance
  measurements. This is oracle capture, not the P2 numeric/audit separation.
- P0b2a allowlist: this plan; `crates/causafera-domains/src/hydrology/{mod,evolution,projection}.rs`;
  `crates/causafera-domains/tests/hydrology_substage_oracles.rs` and its golden files;
  canonical performance evidence README/checksum files and P0b2a evidence.
  The discovered legacy rejection also authorizes the directly related TODO-HYDRO-005 entry
  in `docs/development/todo-backlog.md`; its correction is outside this measurement wave.
- Populated runtime continuation goldens and the remaining measurement/overhead closure are
  subsequent P0 work. P1 remains gated on the complete P0 acceptance criteria.

- P0b2a: initial API test was RED (missing projection type/entry point). Added an optional owned
  diagnostic projection after each of the nine existing substages; production `propose` uses the
  same implementation with no observer. Three explicit-value goldens and seven direct tests pass.
  Every stage conserves water, final cell/edge projections match proposal values, same-input full
  proposals are unchanged, copies cannot feed back, numeric forcing order is independent, and
  rejection emits only a prefix. An independent vertical calculation checks rounding and volumes.
- Material finding: the constructed heterogeneous four-cell/two-forcing legacy request rejects
  with `AcceptedExceedsRequested` even without diagnostics. TODO-HYDRO-005 and a negative oracle
  retain the limitation; no numerical correction is authorized during P0 measurement. P1 must
  explicitly account for it rather than treating rejection as desired V10 semantics. A stale
  comment about boundary-export accounting was corrected: routing updates the sink accumulator;
  substage eight finalizes receipts. Source behavior, rather than the stale comment, was followed.
- Actual P0b2a checks: domain suite 202 passing tests; direct seven-test target rerun after final
  assertions; existing runtime profiling-equivalence/legacy targets eight passing tests; focused
  domain/runtime all-target/all-feature Clippy `-D warnings`, format and whitespace checks passed.
  [Evidence and complete file inventory](../docs/performance/evidence/performance-redesign/p0b2a-substage-oracles/README.md).
  No new performance campaign or full workspace/frontend validation is claimed. Prior audit
  environment failures persist. Populated continuation and measurement closure remain outstanding.

- P0b2a checkpoint: `73e07c155cafc45d0c9d5e17d8cf191d9fc4160f`
  (`test: checkpoint P0b2a legacy hydrology substage oracles`). Status and staged/unstaged diffs
  inspected; 16 explicit paths staged; staged whitespace and direct seven-test target passed
  immediately before committing. Working tree clean after checkpoint.
- Next green wave P0b2b owns only runtime semantic-oracle tests/support and their golden artifacts,
  this plan and canonical performance evidence README/checksums. It will capture a small wet
  12-tick production world and populated contact/mana/thermal continuation, with save/open and
  future-step checks. This is correctness evidence, not a replacement for timed-out wet9/12 runs.

- P0b2b captures bounded revision-2 envelopes (all persisted continuation sections plus their
  history anchor), decoded through existing typed section codecs, and separate JSON numerical /
  source-anchor projections at each tick. These envelopes require their matching history; they
  are not standalone legacy snapshots. The P1 exhaustive runtime-field inventory is still owed.
  `crates/causafera-runtime/Cargo.toml` and `Cargo.lock` join the allowlist solely for the already
  locked `flate2` dev dependency used to read compact golden fixtures without external commands.

- P0b2b: two one-chunk production worlds now match explicit numerical/source-anchor projections
  and all persisted typed continuation sections at every tick 1–12, plus exact bounded envelope
  bytes/header/history anchor. The populated recipe causally bootstraps two actors from population
  16; it records 18 contacts/actions, 70 perceived features and a mana-mediated material change.
  Both retain evolving mana/thermal state and zero water/thermal residuals. A real populated wet
  bundle saved at tick 6 reopens with zero replay/loss and matches uninterrupted summaries and
  every persisted typed section through tick 13. These are correctness oracles, not replacement
  nine-chunk performance samples. Bounded snapshots require matching external history; the hot
  trace cache is derived. P1's complete runtime-field/history-read inventory remains required.
- Actual P0b2b checks: all three new release tests passed individually under 45-second command
  limits (8.66 / 8.76 / 23.56 seconds test body); existing material-loop mana-disabled negative
  control passed. Runtime all-target/all-feature Clippy `-D warnings`, format, Cargo metadata and
  whitespace checks passed. Initial missing-fixture failure retained; the capture adapter is
  removed and final golden tests only read fixtures. No runtime/codecs/equations changed.
  [Evidence and complete file inventory](../docs/performance/evidence/performance-redesign/p0b2b-continuation-oracles/README.md).
  Remaining P0 gates are missing measurement coverage, instrumentation overhead and attribution
  closure; P1–P11 remain unstarted. Full workspace/frontend checks and prior audit environment
  failures are not claimed resolved.

- P0b2b checkpoint: `5c987ae17f71f41584a3ce1a1b9578eb5380db24`
  (`test: checkpoint P0b2b wet and populated continuation goldens`). Status and staged/unstaged
  diffs inspected; 48 explicit paths staged; evidence/fixture hashes, new README links, staged
  whitespace and a direct wet twelve-tick test rerun passed before committing. Tree clean after.
- Next green wave P0b3 owns `crates/causafera-runtime/examples/simulation_cost_native.rs`, shared
  `examples/simulation_cost/{allocator,runner}.rs`, direct harness tests, this plan and canonical
  performance evidence README/checksums. Add a true System-allocator control with unavailable
  allocation metrics explicitly null; keep the counted binary for allocation measurements.
  Compare the same small wet1 workload in native/timer-off, counted/timer-off and counted/timer-on
  modes with three short interleaved repetitions, each child capped at six seconds (54 seconds
  total child budget). This small diagnostic probe is not a repeat of the approved 36-run matrix
  or a statistical closure claim; it resolves the previously unmeasured allocator-wrapper control.

- P0b3: native System control added; shared runner accepts exact canonical wet1 and emits schema-2
  diagnostics with unavailable allocation metrics null. Initial missing-target failure exited 101.
  Eight shared harness test executions, focused runtime all-target/all-feature Clippy, two release
  builds and entry-point audit (32 entries / 22 tests) passed. No production runtime code changed.
- Nine interleaved wet1/one-tick children (three repetitions each native/off, counted/off, counted/on)
  completed under six-second caps, all with exact numerical/anchor/digest and save/open equality;
  all match P0b2b's independent tick-one projection. Source fingerprint was identical across all
  nine, with no concurrent builds/tests/edits. Native counters were null, counted counters present;
  active exclusive timings reconcile exactly. Median tick seconds 0.671063 / 0.654575 / 0.659242;
  these noisy short samples do not justify an overhead percentage. Disabled hooks remain present
  in both binaries, and the one-chunk sample does not replace the nine-chunk matrix.
  [Raw evidence, verifier, source/binary identities and file inventory](../docs/performance/evidence/performance-redesign/p0b3-allocator-controls/README.md).
  All 73 archived report-file hashes and the independent-golden verifier passed. Missing
  clone/copy/all-hash/all-SQL measurement coverage and profiling closure still gate P1.

- P0b3 checkpoint: `27fe2c14053abffccd7bf0e0b31782610091cddb`
  (`perf: checkpoint P0b3 native allocator and timer controls`). Status and staged/unstaged diffs
  inspected; 18 explicit paths staged; shared harness tests rerun (eight passing executions),
  staged whitespace, all evidence hashes, new README links and the independent-golden report
  verifier passed before committing. Working tree clean after checkpoint.
- Current exit-gate assessment: numeric substage goldens, twelve-tick wet/populated persisted
  continuation oracles, real save/open/future equivalence and native allocator controls now exist.
  P0 remains open for missing clone/copy/all-hash/all-SQL attribution, overhead representativeness
  and closure of any >10% unexplained stage. Existing audit-source-suite environment failures
  remain recorded, with no bypass or claimed repair; full workspace/frontend checks remain unrun.
  No P1 contract, continuation inventory or V10 implementation has started, and no whole-plan
  completion or statistical performance claim is made.

### P0b4 attribution closure (2026-12-28)

- Scope: the three gates left open after P0b3 (clone/copy/all-hash/all-SQL attribution, overhead on
  a representative workload, no stage with more than 10% unexplained time). Work ran on branch
  `perf/p0b4-attribution-closure`; no equation, identity, digest, persistence or protocol changed.
- Checkpoints: `c03c5ed` (SQL, digest, deep-copy and heap attribution), `2655857` (checkpoint count),
  `1384644` (bootstrap, save and teardown phases), `4b9dc12` (publication spans), `32ba51d` (open
  import and replay phases), `73177e4` (cache-construction span moved to the open path; in `32ba51d`
  it fired only during bootstrap and a whole-session test did not catch it).
- Gate result at `4b9dc12`, 16 of 16 children completed: worst unexplained share bootstrap 0.29%,
  tick 4.90%, save 3.86%, open 2.96%, shutdown 0.01%. Two earlier passes failed the gate on short
  stages and are retained. wet9 one-tick medians before the hooks vs fully instrumented:
  tick 5.838/5.983 s, save 1.752/1.822 s, open 6.122/6.423 s; three samples, not a statistical
  overhead estimate. Typed projections equal across all modes and equal to the P0b1 archive.
- Checks: at `73177e4`, runtime release suite 502 passed (2 ignored, thousand-tick case filtered);
  remaining workspace crates in release 692 passed (4 ignored); workspace all-target/all-feature
  Clippy `-D warnings`, formatting, whitespace and entry-point audit passed. A debug run of the
  remaining crates was interrupted by its 500-second limit and is not counted. Audit source suite:
  84 passed, six pre-existing environment failures. `xtask ci` and frontend checks were not run.
- Limits: `open.replay` is named but unsampled (saved-head reopen replays zero ticks); `perf` and
  `samply` are not installed; SQLite internal I/O and WAL `fsync` stay inside `store.*` spans.
  [Evidence](../docs/performance/evidence/performance-redesign/p0b4-attribution-closure/README.md).
- Attributed for later waves (measurements, not forecasts): `reader.evidence` lookups lead ticks 1
  and 3, `store.insert_indexes` leads the checkpointing tick and save, and
  `reader.validate_indexed_frame` is 83% of a three-tick open. P1 is the next wave.

### P1 execution (2026-12-28)

Branch `perf/p1-continuation-contracts`, on top of the P0 branch. No execution behaviour changed; the
only production-source edits are new definitions and a `cfg(test)` batch capture in `hydrology.rs`.

| Wave | Commit | Content |
| --- | --- | --- |
| P1a | `daefc23` | Seed layout, ChaCha12 and sampling vectors; phase order |
| P1b | `d52ca03` | Address, reference, cause set, subject, lineage and ordering types with goldens |
| P1c | `8496e39` | Producer and operation ranks checked against recorded V9 edges |
| P1d | `0ac44eb` | Field classes, history-read inventory, erasure, scratch and resume checks |
| P1e | `1929379` | Page key, page tree, commit and experiment root definitions with goldens |
| P1f | `0bb7765` | Contracts filed as Proposed |
| P1g | `b4f26e9` | Recorded resume outcome for every continuation field |

Contracts: [RFC-PERSIST-003](../docs/rfc/RFC-PERSIST-003.md) and [ADR-007](../docs/adr/ADR-007.md),
both accepted by the maintainer on 2026-12-28.

Findings: no production system draws from its random stream; `aggregate_actor_pool` is persisted and
digested but never written; six continuation fields are absent from the V9 physical digest;
`representation_change` is committed in the Physics hydrology batch although `parameters.rs` says
`Phase::Resolution`; the `Scheduler` doc comment lists six of seven phases; the maturity matrix still
says eight.

Acceptance closed three items: the invariant additions, scoped RFC notes and TODO-PERF-004 wording
are applied; every Continuation field has a recorded resume outcome (findings in RFC-PERSIST-003,
"Continuation state"); unsupported-major controls and cache-policy root invariance moved to P3/P4.

The resume outcomes are not all influence: some fields are kept state that nothing read within the
probed ticks, so their necessity rests on state identity rather than on a demonstrated reader.

The three history reads are resolved as specification only; P2 implements them.

Checks at `b4f26e9` plus the acceptance documents, in release: the runtime crate's lib, test and
example targets 515 passed, 2 ignored, `a_thousand_tick` skipped; the rest of the workspace 713
passed, 4 ignored; workspace clippy with `-D warnings`, `cargo fmt --check`, `git diff --check`, the
entry-point audit and links in the changed documents passed. The continuation inventory tests also
pass in the debug profile. Not run: the thousand-tick case, the full debug-profile suite,
`cargo run -p xtask -- ci`, the source-test audit and pnpm checks.

### P2a execution (2026-12-28)

Branch `perf/p2-kernel-audit-boundary`, on top of the P1 branch.
`HydrologyEvolutionModel::advance` runs the nine substages without building events, receipts, coarse
records or proposal keys, and returns the next state, forcing accounts, the ledger and the operation
that last changed each value. `propose` is the same code witnessed. The runtime still calls
`propose`; nothing uses `advance` until P2d.

Equivalence on the three substage-oracle worlds and two sealed-edge worlds, over four ticks: states,
ledger, forcing accounts, every substage projection and refusals agree, and the recorded origins are
the anchors the witnessed changes would install. Every operation that changes a value occurs.

On one 1,000-cell chunk without forcing, the numeric tick's heap allocations do not grow with the
number of transfers. Forced cells still allocate for their settlements, which are state; dense
workspaces are P7.

Kernel timing on that chunk (release, Ryzen 9 7950X3D, mean of 200 calls, three repeats within 1%):
with forcing 5.12 ms witnessed and 1.36 ms numeric; without, 3.51 ms and 0.88 ms. This is the domain
call alone. It says nothing about tick time, which in V9 is led by history reads and writes, and the
runtime does not use the numeric entry point yet. The timing harness was temporary and is not kept.

Checks, in release: the runtime crate's lib, test and example targets 515 passed, 2 ignored,
`a_thousand_tick` skipped; the rest of the workspace 721 passed, 4 ignored, with every V9 golden
unchanged; workspace clippy with `-D warnings`, `cargo fmt --check` and `git diff --check` passed.
Not run: the thousand-tick case, the full debug-profile suite, `cargo run -p xtask -- ci`, the
source-test audit and pnpm checks.

Finding: V9 records a forcing settlement after the later vertical substages and lets it take the
surface anchor back, so a rained-on cell's `surface_last_change` names the rain even when
infiltration or evapotranspiration moved the surface afterwards. It is kept here, because changing it
changes V9 identities and is a contract decision. A test pins it.

### P2b execution (2026-12-28)

`ThermalFieldSet::advance_evolution` runs the same injection, exchange and conservation code as
`propose_evolution` without face records, boundary records, receipts or parent lists. It reports the
changed cells, the unchanged cells an injection passed through (they take its anchor too), the
injecting reservoirs, budgets, material exchanges and the ledger. It agrees with the witnessed tick
over five ticks of three worlds, one with a pass-through cell and material exchange, and fluxes add
no allocations. The runtime does not call it until P2d. Not measured: thermal kernel time.

Checks, in release: runtime 515 passed, 2 ignored, `a_thousand_tick` skipped; the rest of the
workspace 724 passed, 4 ignored, V9 goldens unchanged; clippy with `-D warnings` and
`cargo fmt --check` passed. Not run: the same checks listed as not run under P2a.

### P2c1 execution (2026-12-28)

`CausalHandleTable` in `causafera-core` implements D28 and the anchor epoch rule of RFC-PERSIST-003:
it issues handles, resolves them to addresses, answers anchor descent without holding any parent and
drops unlisted entries. Its answers match a walk over the whole history for every event after every
commit on 200 random 120-event DAGs. It refuses an unknown parent, and refuses as anchor an event
that already has a child, which is the precondition the epoch rule rests on. Nothing consults it yet.

Open before the runtime can use it: feed it from every producer and compare with
`trace_descends_from` (including whether `experiment.rs` moves the anchor to an event already cited);
roll it back with a refused tick; list the live handles of every continuation field; encode it (P3).

Checks: `causafera-core` 88 passed; clippy on that crate with `-D warnings`; `cargo fmt --check`.
Not run: other crates, which this wave does not change.

### P2c2 execution (2026-12-28)

In unit tests the runtime now checks the handle table against its own history: whenever the mana
anchor moves, nothing may already cite the new anchor, and whenever a mana batch looks for a
descendant, a table rebuilt from the history must answer as `trace_descends_from` does. Both anchor
movers (`mana.rs`, `experiment.rs`) meet the precondition. With inheritance disabled in the table,
74 of the unit tests fail.

It found an error in P2c1: the history store numbers from zero and the table issued from one. The
table now issues from zero, so a V9 handle equals its `TraceId`.

The other two history reads. Genesis needs no new mechanism while V10 audits the bootstrap prefix,
as RFC-PERSIST-003 requires: its read-back is of records it has just committed. The experiment
receipt still reads `export_snapshot().next_trace_id`, which clones the retained history.

Open for P2d: a numeric tick omits parent lists, so anchor descent must either be shown never to
reach a mana event through a thermal or hydrology event, or be carried through the kernel. Not
established. By reading only: surface pattern samples cite `last_transition`, which a thermal
exchange does not set.

Checks, in release: runtime 516 passed (506 plus 10 example tests), 2 ignored, `a_thousand_tick`
skipped; `causafera-core` passed; workspace clippy with `-D warnings`; `cargo fmt --check`. Not run:
tests of the other crates, and the checks listed as not run under P2a.

### P2c3 execution (2026-12-28)

The handle table can open a tick and roll it back, including the handles it issued and marks it
changed on older entries. The dense-event closure of D30 is checked on the history at every mana
anchor decision and on a three-tick wet world, which resolves the question P2c2 left open. The
experiment receipt reads `next_trace_id()` instead of cloning the history; it stays a declared
history read until V10 derives the address.

This closes P2c. D25's "other domains behind a witness boundary" needs no kernel split outside
hydrology and thermal: the other producers emit few events and keep building parents.

Checks, in release: runtime and core, all targets, 606 passed, 2 ignored, `a_thousand_tick` skipped;
workspace clippy with `-D warnings`; `cargo fmt --check`. Not run: tests of the other crates.

### P2d1 execution (2026-12-29)

`runtime/src/causal_ledger.rs` is the one place ticks commit. A V10 session addresses events and
holds handles; without audit its store gains nothing after genesis. A V10 tick publishes no V9
history and stages no evidence. Dense domains still build witnesses in this wave.

On the production loop with an experiment source (8 ticks) and on the wet world (3 ticks), every
continuation and recipe field of V9, V10 with full audit and V10 without audit is equal after every
tick, with each causal reference compared as an address. The unaudited session's history is replaced
by a reader that fails on any call. Making the V10 anchor rule answer false fails both comparisons at
tick 2. Every address of an audited wet run is unique and, aggregation events aside, has a
registered operation.

Checks, in release: runtime and core, all targets, 609 passed, 2 ignored, `a_thousand_tick` skipped;
workspace clippy with `-D warnings`; `cargo fmt --check`. Not run: tests of the other crates.

### P2d2 execution (2026-12-29)

A V10 session without audit computes thermal ticks through `advance_evolution` and commits the same
events in the same order without parents (`runtime/src/thermal/numeric.rs`). It builds no thermal
receipts or boundary records. `ThermalNumericTick::install_committed_traces` anchors the next state;
the domain audit test compares it with the witnessed installation, including cells an injection
passed through. The V9, audited and unaudited runs stay equal.

Checks, in release: runtime, core and domains, all targets, 823 passed, 2 ignored, `a_thousand_tick`
skipped; workspace clippy with `-D warnings`; `cargo fmt --check`. Not run: tests of the other
crates.

### P2d3 execution (2026-12-29)

A V10 session without audit computes hydrology ticks through `HydrologyEvolutionModel::advance`
(`runtime/src/hydrology/numeric.rs`). It commits the same proposal keys, representation changes
included, without parents, and keeps no transfer receipts, conservation receipt or aggregation
nodes. `apply_hydrology_tick` is shared with the witnessed path; its evidence is now optional. The
rule that committed batches must still be retained applies to sessions that retain evidence
(`BatchWindow::Retained`), and imports keep requiring it. Aggregation events carry a derived bit in
their address operation so they cannot collide with the transition that produced them.

V9, V10 with full audit and V10 without audit are equal after every tick on the production loop,
the wet world and a rained-on world, and the compared worlds include representation changes. A tick
that hydrology refuses leaves handles and continuation unchanged under both taps, and the retry
equals an undisturbed control. Before the change an unaudited two-tick wet run retained 35960
receipts and 20247 aggregation nodes.

Each dense event still allocates a proposal key, a subject entry and a handle. Those leave with the
dense workspaces of P7 and the paged state of P3.

Checks, in release: runtime, core and domains, all targets, 827 passed, 0 failed, 2 ignored,
`a_thousand_tick` skipped; workspace clippy with `-D warnings`; `cargo fmt --check`;
`git diff --check`. Not run: tests of the other crates.

### P2e execution (2026-12-29)

`Runtime::advance_tick` commits a tick and returns `TickCommitSummary`; `tick()` adds the read
model; `run_ticks` builds only the final one (before, it built one per tick and one more). A V10
session refuses `tick`, `run_ticks`, snapshots, exports, history handles and observer views with
`RuntimeError::ContinuationSession`, before anything is committed: they are V9-shaped and would name
events V9 history never recorded. A full audit that runs out of budget refuses the tick whole,
including records earlier systems had appended.

End to end, `examples/continuation_cost`, release, Ryzen 9 7950X3D, in-memory sessions, one warm-up
tick then eight timed; median milliseconds per tick (five repetitions; a repeat of one to three
agreed within 4%). All four engines ended with identical water in every cell.

| Workload | V9 `tick()` | V9 `advance_tick()` | V10 full audit | V10 no audit |
|---|---:|---:|---:|---:|
| wet1 | 565.2 | 562.1 | 69.6 | 4.91 |
| wet9 | 5367 | 5351 | 842 | 53.1 |
| dry9 | 1045 | 1042 | 325 | 23.8 |

These compare unequal services: V10 keeps no history, publishes nothing and cannot be saved, while
V9 does all three in memory. P4 and P5 put a price on durability and replay, so the ratio is an upper
bound on what the finished design can gain, not a result of it.

Checks, in release: the whole workspace with all features and targets, 1250 passed, 0 failed,
6 ignored, `a_thousand_tick` skipped, every V9 golden unchanged; workspace clippy with
`-D warnings`; `cargo fmt --check`; `git diff --check`. Not run: the thousand-tick case, the full
debug-profile suite, `cargo run -p xtask -- ci`, the source-test audit and pnpm checks.

### P3a and P3b execution (2026-12-29)

`PageMap` (`persistence/src/page_map.rs`) holds the radix tree of `page_tree_root` and rehashes only
changed paths, each node once per root request. Over 40 random histories of 600 insertions,
replacements and removals its root equals the from-scratch definition; not invalidating a parent
node fails that comparison at the sixteenth step of the first history.

`Page` (`persistence/src/page_codec.rs`) is format major 1: magic, format, page key, schema version,
codec, length, digest and at most 1 MiB of payload. The digest covers the schema version and the
decoded payload, so storage cannot move a root. Every truncation, every single flipped byte,
trailing bytes, an unknown format or codec, an oversized declared length, a wrong key and a wrong
digest are refused with typed errors before allocation. Only the raw codec exists; compression is
P3e.

Checks, in release: `causafera-persistence`, all features and targets, passed; clippy on that crate
with `-D warnings`. Not run: other crates, which these files do not change.

### P3c execution (2026-12-29)

`Runtime::continuation_pages`, `continuation_root` and `from_continuation_pages`
(`runtime/src/continuation_pages.rs`) implement D35; `CausalHandleTable::restore` rebuilds the
handle table from the dictionaries. A walk over every reference of the snapshot types destructures
them exhaustively.

A session resumed from its pages alone equals the uninterrupted one in every continuation field and
page after every tick, on the production loop, the wet world, a world saved before its rain falls
and genesis. Full-audit and unaudited sessions write identical pages at every tick, which closes the
equal-continuation-root criterion carried from P2. Missing, repeated, moved, revised or truncated
pages are refused, and about sixty single-bit damages per page are each refused or load as exactly
the damaged set.

Not yet done: each section is encoded whole in memory and split into 1 MiB pages, so there is no
partition by chunk, no separation of substrate from dynamic values and no dirty-page reuse; pages
are not written to a store; compression is absent.

Checks, in release: the whole workspace with all features and targets, 1262 passed and one source
guard failed on an unwired file of the next wave; with that file fixed the guard passes. 6 ignored,
`a_thousand_tick` skipped, every V9 golden unchanged; workspace clippy with `-D warnings`;
`cargo fmt --check`; `git diff --check`. Not run: as listed under P2e.

### P3d execution (2026-12-29)

`PageStore` (`persistence/src/page_store.rs`) keeps pages as immutable objects named by key and
digest and manifests named by their page-tree root. Objects are written, synced and renamed before
the manifest that names them, and unchanged pages are not rewritten. A damaged, missing or oversized
object and every single-byte damage or truncation of a manifest are refused; a manifest listing
less than its root commits to is refused, and disabling the root check fails that test. It records
no current head; that belongs to the P4 catalog.

Checks, in release: `causafera-persistence`, all features and targets, passed; clippy on that crate
with `-D warnings`.

### P3e execution (2026-12-29)

`Runtime::save_continuation` and `open_continuation` put the page set in a `PageStore` directory and
resume from a root. The stored session reopens equal, later saves reuse unchanged pages and earlier
roots stay readable.

`examples/continuation_cost`, release, Ryzen 9 7950X3D, btrfs on NVMe, one measurement after five
ticks without audit:

| Workload | Payload | Encode | First save | Save one tick later | Open |
|---|---:|---:|---:|---:|---:|
| wet1 | 539 KB, 13 pages | 1.4 ms | 27 ms | 19 ms | 46 ms |
| wet9 | 4.8 MB, 17 pages | 15 ms | 54 ms | 43 ms | 83 ms |

On wet9 encoding alone is over a quarter of the 54 ms tick, and a tick later 11 of 17 pages and
most bytes are rewritten because a section is one object. A continuation root in every committed
tick (P4) therefore needs partitioned pages that are encoded only when changed.

Checks, in release: causal-ledger tests (18) pass. Workspace checks follow with the next wave.

### P4a execution (2026-12-29)

`causafera_persistence::Journal` is the durable record of a V10 experiment: one SQLite database
(`journal.sqlite`, WAL, `synchronous=FULL`) holding the identity (executor recipe, trace registry,
checkpoint interval) and one row per completed tick with its predecessor, input batch, continuation
root, compact audit digest and `CommitRoot`. A lock file leases the directory to one writer. Only
the successor of the head can be appended, the row is durable when `append` returns, and
`since_checkpoint` returns the newest checkpoint and every later commit after recomputing each
commit root and predecessor link. A creation interrupted before its transaction can be repeated.

The journal stores no page bytes: a checkpoint is the page set named by that row's continuation
root, so the caller must make the page set durable before appending the row.

Evidence: 6 journal tests; with the chain check disabled, the edited-row and deleted-row tests fail;
`cargo test --release -p causafera-persistence --all-features` 145 passed, 0 failed, 1 ignored;
clippy for the package, fmt and `git diff --check` clean. Not yet covered: process-kill and
fsync-failure injection, `GroupCommit`, input admission.

### P4b execution (2026-12-29)

`runtime::DurableSession` (`runtime/src/durable.rs`) joins the unaudited V10 session, the page store
and the journal in one directory. `create` leases the directory, makes the genesis page set durable
and then writes the genesis row; `advance_tick` returns only after the tick's row is durable, writing
the page set first on a checkpoint tick; a tick that ran but was not recorded ends the session.
`open` restores the newest checkpoint, checks the recipe fingerprint and the trace registry digest,
and replays the tail comparing each continuation root. `Journal::reserve` was added so that the lease
precedes the genesis page writes.

The sweep `a_resume_from_any_tick_reaches_the_same_pages` found the defect in D36 (RED: world `rain`,
resumed at tick 0, differs at tick 3). V9/V10 comparisons now exclude that one value and compare the
two audit taps with it.

Not covered: process-kill and fsync-failure injection, `GroupCommit`, input admission (no input
exists), compact audit. Every tick encodes the whole page set to compute its root (15 ms for the 4.8
MB case measured at P3e); dirty-page reuse remains under P3.

### P3f execution (2026-12-29)

Hydrology has its own V10 page layout (`runtime/src/continuation_pages/hydrology.rs`, page schema
version `0x0101`): a head (policy, sequences, metrics, resolution, active region, forcing),
boundaries, the object registry, and per chunk the cell values, cell origins, substrate, conveyance
edge values and edge origins. Each page carries its own address dictionary. Pages are written from
the live state, so encoding no longer clones hydrology. The V9 section codec was split into part
functions parameterised by how a reference is written; V9 bytes were compared with `HEAD` on 18
states of three benchmark worlds and are identical.

Measured on the wet 9-chunk benchmark, release, one run: 60 pages, 4.8 MB, of which a tick changes
44 pages and 3.3 MB; encoding 12.4 ms (14.7 ms before). Every changed and unchanged page is still
encoded to learn which changed, so the P3 goal of hashing only changed pages is not met: it needs
change tracking in the state.

Still open in P3: the same value/origin separation for the other sections and hence a physical root,
change tracking, the clone of the other sections during export, zstd (the crate is not vendored and
fetching a dependency needs the user's approval), the larger-than-256 MiB codec fixture and the
serialization scratch bound.

### P4c execution (2026-12-29)

`causafera_persistence::failpoint::reach` names sixteen points between the writes of the page store,
the journal and the durable session; it does nothing without the `failpoints` feature, which only the
runtime's dev-dependency enables. `runtime/tests/durable_crash.rs` runs a session in a child process
that aborts, or gets an I/O error, at each point's 1st to 55th occurrence, then requires the
directory to open at the last acknowledged tick or the next one with that tick's exact root and to
continue. A directory left before genesis reports `JournalError::Missing` (it reported a database
error before the matrix found it) and can be created again.

Evidence: 3 tests passed (7.5 s, release); with checkpoint pages written after their journal row, both
matrix cases fail with "the manifest is missing".

What it does not show: an abort keeps the operating system's cache, so power loss, torn sectors and a
lying `fsync` are not covered. SQLite's own crash safety is relied on, not tested here.

### P4d execution (2026-12-29)

`DurableSession::save` writes the head's page set and marks its row a checkpoint, so that opening
replays nothing. `open_report` states the checkpoint tick, the replayed ticks and the pages and page
payload bytes read. `causafera_persistence::scrub` verifies the commit chain from genesis
(`Journal::scan`) and every page of every checkpoint, each shared object once, and can be cancelled
between commits. Tests: a saved tick opens with no replay; damage to an object only an old checkpoint
reaches leaves opening intact and fails the scrub at that checkpoint's tick.

The checkpoint mark is not part of `CommitRoot`: it says where a resume may start, not what happened.
A scrub cannot detect a journal truncated to an earlier head; that needs a root held elsewhere.

### P3g execution (2026-12-29)

Building the address dictionaries was about 9 of the 12 ms that encoding the wet 9-chunk
continuation took: several `BTreeMap`s per page over 45k references. It now sorts and deduplicates
vectors; the page format is unchanged. Encoding with its root went from 13.4 to 6.2 ms, and a durable
tick from 65.0 to 58.1 ms against 47.1 ms in memory (wet 9-chunk, 100 ticks, one release run on a
loaded machine; 1-chunk: 7.4 to 6.7 ms against 4.1 ms). Encoding, not `fsync`, was most of the
durable overhead, so it came before `GroupCommit`.

### P5a execution (2026-12-29)

`Runtime::advance_tick_witnessed` commits one tick of an unaudited V10 session and returns its
`Witness` values (`runtime/src/causal_ledger/witness.rs`). `DurableSession::witnesses(tick, cancel)`
(`runtime/src/historical_replay.rs`, `Journal::replay_of`) restores the newest checkpoint before the
tick, replays comparing every continuation root with the journal's, witnesses the tick and returns it
bound to its commit root; the live session is not touched, and cancellation is asked per tick.

Evidence: witnesses are equal whether the session ran from genesis or resumed at any tick (four
worlds, six ticks; RED found the node numbering and the handle in the coarse fingerprint); witnessing
changes no continuation root; kinds, flattened cause counts and effect targets equal the eager
`AuditTap::Full` records; archive answers equal live witnesses.

Still open in P5: parents and children queries, pagination, coverage claims, negative evaluations,
typed evidence views, caching, budgets beyond per-tick cancellation, and the eager/lazy comparison of
fingerprints (only kinds, cause counts and targets are compared with the eager records).

### P7a execution (2026-12-29)

Lateral routing (substages 5 and 6) moved to `hydrology/evolution/routing.rs` and keeps per-cell
values in flat arrays addressed by canonical position, with sorted vectors for receiver grouping and
one set of buffers for both passes. Largest-remainder allocation has one implementation that can keep
its buffers. No formula, order or output changed.

Reference (`domains/tests/hydrology_routing_reference.rs`, written and passing on the old executor,
`fd794d8`): a plain ordered-map solver over public types reproduces both routing substages on eight
generated three-chunk worlds, and pinned digests cover the whole proposal and numeric tick of four of
them. The digests caught a planted change of the demand tie-break; the reference solver alone did not.

Evidence, one release build against the previous commit on the same machine (`--all-features`,
`AuditTap::None`, median of five batches of 40 ticks, two alternating runs): wet 9-chunk 42.2 to
29.2 ms per tick, wet 1-chunk 3.59 to 2.46 ms. Heap allocations of one numeric hydrology tick over a
flowing lattice: 704 (1 chunk) and 2,755 (4 chunks) before, 43 and 58 after. Byte-copy counts were
not measured.

Still open in P7: vertical passes, conveyance and forcing still use maps (conveyance allocates per
edge, forced cells per settlement); `numeric.rs` commit and install; redundant whole-state clones;
thermal and mana paths; cached topology across ticks.

### P7b execution (2026-12-29)

The numeric tick names each anchored value by a slot in one key list, sorts an index over it and
commits the distinct keys in key order; the two ordered maps and their key copies are gone. Handle
order, addresses and saved state are unchanged: `runtime/tests/v10_reference.rs` (`828d15f`, recorded
on the previous code) pins continuation roots and witnesses of three worlds.

Evidence, same method as P7a, two alternating runs on a machine with other load: wet 9-chunk 29.0 and
29.7 to 28.2 and 27.2 ms per tick, wet 1-chunk 2.45 to 2.35 ms. The gain is small; each anchored value
still allocates its key and the table remains an ordered map.

### P7c execution (2026-12-29)

The profile after P7a had two things rebuilt every tick from unchanged inputs: the resolution plan
(about 4.4 ms on wet 9-chunk) and the resident terrain, regenerated from the world seed. Both are now
kept by the runtime's hydrology system. `HydrologyPlanCache` (`domains/src/hydrology/plan_cache.rs`)
holds copies of everything a plan is built from and reuses it only while all compare equal, so there
are no dependency epochs to maintain; a witnessed or legacy tick still builds its own. Terrain is a
function of seed and chunk and is regenerated only when either changes.

Evidence: `domains/tests/hydrology_plan_cache.rs` (a rebuild for each changed input, none otherwise,
every kept-plan tick equal to a fresh one); V10 reference unchanged. Same method as P7a, two
alternating runs: wet 9-chunk 28.1 and 27.4 to 19.9 and 19.8 ms per tick, wet 1-chunk 2.37 and 2.36
to 1.71 ms.

### P7d execution (2026-12-29)

Conveyance release moved to `hydrology/evolution/conveyance.rs`. It addresses edges by their position
in key order, groups receivers in a sorted vector and drops the copy of pre-release storage, which the
room computation never needed because it runs before anything moves. The reference solver gained the
release substage first (`9df315c`, passing on the previous code); proposal digests and the V10
reference are unchanged.

Evidence, same method as P7a, two alternating runs on a machine with other load: wet 9-chunk 19.9 and
20.0 to 17.2 and 17.4 ms per tick, wet 1-chunk 1.71 to 1.44 and 1.45 ms. The edge working set and the
rebuilt conveyance graph are still ordered maps.

### P2f execution (2026-12-29)

P2 left a defect: `CausalHandleTable::retain` existed and nothing called it, so a running V10 session
kept every handle it ever issued. On wet 9-chunk the table passed two million entries by tick 200 and
resident memory grew by about 0.7 MiB per tick. A resumed session holds only the handles its pages
name, so the sweeps that compare resumed with uninterrupted runs could not see it.

An unaudited session now collects after a completed tick, when the table exceeds four times what was
named at the last collection plus 65,536: it keeps the handles the state's references name (the walk
the pages are written from, with a matching one for hydrology) and the anchor. A named handle that is
not held fails the session. An audited session keeps every record and is not collected.

Evidence: a bound test on a long wet run (RED: 173,256 handles held, 83,468 allowed); collecting
after every one of 16 ticks in four worlds saves the same pages as never collecting. Wet 9-chunk over
1,000 ticks: 74 MiB resident at ticks 200 through 1,000, 17.2 ms per tick.

### P4e execution (2026-12-29)

`group_commit::GroupJournal` moves a `Journal` to a writer thread. `Journal::append_group` writes a
batch in one SQLite transaction. A batch is written at 32 ticks, 250 ms after its first tick, at once
when it holds a checkpoint, or when a caller asks; `submit` waits while 32 ticks are unforced. A
failed write ends the writer, and later calls report it. `DurableSession::set_durability` selects
`EveryTick` (the default) or `Group`; `durable_tick` and `flush` state and force the durable
frontier. `save`, `witnesses` and `scrub` flush first.

A queued tick is a fixed-size row, because checkpoint pages are written and synced before the tick is
submitted, so the RFC's 8 MiB bound follows from the tick bound.

Evidence: a grouped journal holds the same commits and checkpoint marks as a forcing one; the
process-kill and refused-write matrices pass in both modes, leaving a whole tick each time.

Cost per tick, one release run of 200 ticks repeated three times (default features, interval 64,
btrfs on NVMe, load average about 2 to 6):

| World | In memory | `EveryTick` | `Group` |
| --- | --- | --- | --- |
| wet 1-chunk | 1.62 ms | 4.23 ms | 2.65 ms |
| wet 9-chunk | 19.4-19.9 ms | 29.0-29.2 ms | 27.2-27.4 ms |

On tmpfs both modes cost 2.31-2.34 ms (wet 1) and 25.9-26.3 ms (wet 9). What remains above the
in-memory tick is therefore mostly encoding the continuation pages and hashing their root every tick,
not `fsync`: removing it needs change tracking (P3).

A stalled writer holds the submitter at 32 unforced ticks; with the bound removed that test fails.
The release workspace suite (all features, thousand-tick case skipped) passed 1315 tests with 6
ignored, with clippy and fmt clean; the stalled-writer test was added after that run, which the
persistence suite (150 passed, 1 ignored) and its clippy cover. Not run: the thousand-tick case and
`xtask ci`.

### P4f execution (2026-12-29)

`DurableSession::last_write` returns the journal rows, pages written, pages reused and encoded page
and manifest bytes of the last `advance_tick` or `save`. A tick between checkpoints writes one row
and no page. SQLite's own WAL bytes are not reported.

Input admission is deferred, not done: no session accepts external input, every commit records the
empty batch, and `require_applicable` refuses any other. Admission, ordering and deduplication are
written together with the first producer of such input.

### P3h execution (2026-12-29)

The commit path has spans (`continuation.export`, `.sections`, `.hydrology`, `.dictionary`,
`durable.root`, `durable.journal`). On the wet 9-chunk world they showed two tree lookups per handle
while building the address dictionaries, one for the address and one for anchor descent.
`CausalHandleTable::resolve_ascending` answers both in one pass over the table, `retain` uses the
same pass in place of a second set, and a page that refers to no event is now encoded once, not
twice. Page bytes and roots are unchanged (`v10_reference`).

Milliseconds per tick of a durable `EveryTick` session on tmpfs, 60 ticks after 20, release:

| World | Total | Dictionaries | Hydrology pages | Handle collection |
| --- | --- | --- | --- | --- |
| wet 1-chunk | 2.34 to 2.14 | | | |
| wet 9-chunk | 26.2 to 24.0 | 3.28 to 1.16 | 2.04 to 1.51 | 0.85 to 0.51 |

The totals before are from the 200-tick run in P4e and the spans before from a 60-tick run, so the
columns compare as sizes, not to the last digit. Root hashing is 0.97 ms and unchanged. What is left
is proportional to the whole continuation each tick; removing it needs change tracking.

### P5b execution (2026-12-29)

`DurableSession::event`, `parents`, `children` and `more_children`
(`runtime/src/historical_replay/query.rs`) answer from verified replay; one walker serves them and
`witnesses`, restoring one checkpoint and streaming the ticks after it (`Journal::replay_range`,
`Journal::entry`). A `QueryBudget` bounds the ticks whose witnesses are rebuilt and the events
returned. `event` distinguishes found, genesis, absent and cancelled. `parents` lists the causes it
did not look up. A child search states the last tick it searched completely and claims nothing
later; its cursor pins the head commit the search began at, so later ticks do not change the answer,
and a cursor of another history is refused. No derived index exists.

Evidence: against a run that collected every witness, three budgets page the most cited, the longest
cited across, an uncited and a genesis parent to the same list; cancellation resumes; unreadable
pages are errors, not empty answers. Planted faults (ignoring the cursor position; claiming a partly
read tick) each fail the paging test.

Still open in P5: ranges, typed hydrology, thermal and material evidence views, conservation and
negative evaluations, caching, job deduplication, the eager/lazy comparison of fingerprints. A child
search replays every tick it covers; its cost has not been measured.

### P6a execution (2026-12-29)

The CLI creates, opens, resumes, queries and verifies V10 histories (`causafera-cli/src/history.rs`);
`resume` recognizes a V10 directory by its journal, and `create` refuses a directory that is not
empty. `save` is not a separate V10 command: `create` and `resume` end by checkpointing the head.
`history children` returns one budgeted page and states how far it searched; it takes no cursor
across invocations. Tests drive the real binary (`causafera-cli/tests/history_cli.rs`), and the
commands are documented in `docs/simulation/long-run-experiments.md`.

Still open in P6: observer, wire and Explanation references to V10 events, asynchronous query jobs,
`upgrade-to-v10` and migration proofs, summary and raster provenance.

### P7e execution (2026-12-29)

Two structures were rebuilt or searched as trees although their shape cannot change.
`HydrologyConveyanceGraph::settled` gives the graph after a tick by copying it and writing each
edge's water, sharing the outgoing index, instead of constructing and validating every edge and both
indices again. `CausalHandleTable` keeps its entries in a vector ordered by handle: handles are
issued in order, so a commit appends, `retain` is one pass and a lookup is a binary search.
Numeric results and roots are unchanged (`hydrology_routing_reference`, `v10_reference`).

Evidence: an in-memory V10 session with no audit tap, median of five 40-tick samples after 20 ticks,
release, three alternating runs of the previous commit and this one on an AMD 7950X3D (load average
1 to 5): wet 9-chunk 17.10 to 17.34 before and 13.54 to 13.59 after; wet 1-chunk 1.47 to 1.48
before and 1.19 to 1.20 after, in milliseconds per tick.

### P7f execution (2026-12-29)

A steady tick still allocated for every resident cell: a capped allocation built its own vectors on
each call, and every anchored value encoded its carrier into a new vector and then into a heap
proposal key. The hydrology solver now reuses one set of buffers for its capped allocations,
`HydrologyCarrierKey::encode_into` writes into a kept buffer, the dense commit names values by a
fixed-size runtime key (`causal_ledger/dense_key.rs`, ordered as the proposal keys are, which a test
compares pair by pair) and the ledger's per-tick ordinal counter keeps its memory between ticks.
Proposal keys, handles, numeric results and roots are unchanged (`v10_reference`, `proposal_key`).

Rejected: storing short proposal keys inline in `CausalEventProposalKey`. It removed the same
allocations but made the key 64 bytes wide inside the solver's own structures, and the wet 9-chunk
tick went from about 13.6 to 13.95 ms.

Evidence: `numeric_allocations` counts heap allocations over 20 ticks after 20 in an in-memory V10
session with no audit tap. Per tick, wet 1-chunk went from 12363 to 863 and wet 9-chunk from 110799
to 6638. The test bounds the growth at less than one allocation per added cell. What still grows is
per chunk, per node of the maps keyed by conveyance edge and in the mana field, so "no per-transfer
allocations" is not yet shown for conveyance. Time, same method as P7e, three alternating runs
against the P7e build: wet 9-chunk 13.57 to 13.61 before and 13.34 to 13.36 after; wet 1-chunk 1.19
before and 1.13 to 1.15 after, in milliseconds per tick.

### P7g execution (2026-12-29)

No conveyance edge is added or removed once the graph is built, but the graph held its edges in a
tree that `settled` copied node by node every tick, and the solver built a second tree of its own
working state over the same keys. Both are now vectors in edge-key order, found by binary search
(`evolution/edge_works.rs` in the solver). `HydrologyConveyanceGraph::edges` returns a slice.
Iteration order, encodings, digests, numeric results and roots are unchanged
(`hydrology_routing_reference`, `v10_reference`). The graph's `Debug` still renders the map from face
to edge, so the pinned digests of whole proposals stand as they were.

Evidence: `conveyance_allocations` counts what `settled` costs the allocator: 5 allocations for 31
edges and 166 for 992 before, the same count for both after. One tick 30 of the wet 9-chunk V10
session with no audit tap went from 6626 allocations of 39.1 MB in all to 4600 of 33.3 MB. The
`numeric_allocations` averages went from 863 to 637 (wet 1-chunk) and 6638 to 4612 (wet 9-chunk).
Time, same method as P7e, three alternating runs against the P7f build: wet 9-chunk 13.15 to 13.35
before and 13.00 to 13.05 after; wet 1-chunk 1.13 to 1.14 before and 1.07 to 1.08 after, in
milliseconds per tick.

### P9a execution (2026-12-29)

RED: `v10_scale`, a 49-chunk wet V10 session, refused its first tick with 385122 transfers against
262144. `evolution_limits` now raises the bound for a V10 session, witnessed or not; legacy sessions
keep theirs. The same test saves and resumes that world and advances both to the same root. The
legacy chunk limit (128) and cell limit (131072) still apply to V10.

### P8a execution (2026-12-29)

`rayon` was declared by the workspace and was in the local registry cache; `causafera-domains` now
depends on it. `HydrologyWorkers` is a pool a session owns: `Runtime::set_field_workers`, one by
default, and no part of the recipe, the pages or any root. So far it spreads the demands of each
routing pass by chunk and sorts the outflows, their targets and the anchoring keys. Results are
taken back in chunk order, the first error by chunk wins, and the sorts are of distinct keys or of
slots that receive the same handle.

Evidence: `v10_workers` runs wet and dry 9-chunk and wet 25-chunk worlds with 2, 3, 8 and 32 workers
and requires the continuation root of every one of 12 ticks to equal the one-worker run.

Measured, unaudited V10, release, median of three runs on the 7950X3D (load average 2 to 7), in
milliseconds per tick: wet 9-chunk 13.5 with 1 worker and 11.6 with 8; wet 25-chunk 56.3 and 45.3;
wet 81-chunk 233 and 187. 16 and 32 workers give no more than 8. The P8 gate, 2x end to end on 16
cores, is not met: conveyance, the coarse vertical pass, receiver application and the handle commit
are still sequential. Workers stay off by default.

### P8b execution (2026-12-29)

At 81 chunks the handle commit of a tick's 162 thousand keys was the largest single step, about 32 ms,
half of it looking carriers up in the subject registry one by one and a quarter hashing ordinal
scopes. `SubjectRegistry::walk` answers ascending keys in one pass (`subject_walk`, compared with
`id` key by key) and the ordinal map, which is never iterated, uses a multiply-rotate hash. Neither
changes an address (`v10_reference`, `v10_workers`).

Measured as in P8a, milliseconds per tick: wet 81-chunk 233 to 215 with 1 worker and 187 to 169 with
8; wet 25-chunk 56.3 to 50.6 and 45.3 to 40.4. Against the P7g build, three alternating runs: wet
9-chunk 12.96 to 13.05 before and 12.59 to 12.66 after; wet 1-chunk 1.07 to 1.09 and 1.04 to 1.05.

### P8c execution (2026-12-29)

Conveyance looked the edge below each outlet up in a tree and then searched the edge keys for it,
and the coarse vertical pass looked every member of a block up in the two chunk trees three times,
although a block lies in one chunk. The graph now holds, per chunk, the position of the edge leaving
each cell and, per edge, the position of the edge below it (`downstream`, compared with `outgoing`
by test); conveyance works by position, and a block resolves its chunk once. The graph's `Debug` and
the pinned digests are as they were.

Measured, milliseconds per tick, three alternating runs against the P8b build: wet 9-chunk 12.54 to
12.68 before and 10.24 to 10.31 after; wet 1-chunk 1.04 to 1.05 and 0.81. As in P8a: wet 25-chunk
50.6 to 41.3 with 1 worker and 40.4 to 33.8 with 8; wet 81-chunk 215 to 175 and 169 to 137.

### P8 status (2026-12-29)

Superseded by "P8d execution". The gate was unresolved and field workers stayed off by default. After P8c the parallel stages give
wet 81-chunk ticks of 175 ms with 1 worker and 137 ms with 8, about 1.27x, against the required 2x
on 16 cores; more workers than 8 add nothing. The measurement the gate names, a world of a million
cells, needs P9's limits and has not been taken.

Taken after P9b: on the 1,048,576-cell world eight workers give 1.2x to 1.3x and sixteen no more
(P9c execution). The gate fails there too.

Done of P8's text: independent demands and sorts in parallel with results taken in canonical order,
equal continuation roots for 1, 2, 3, 4, 8, 16 and 32 workers, and a first-error rule that does not
depend on the threads. Not done: a single simulation executor owning the runtime, parallel
conveyance, vertical passes and receiver application, parallel delta application, varied tile sizes
(tiles are chunks), and the CPU, allocation and NUMA report. Each of those stages writes shared
accumulators in canonical order; splitting them per chunk is the work a further attempt at the gate
would start with.

### P8d execution (2026-12-29)

The serial stages of an unwitnessed tick now run over disjoint parts: lateral routing's receiver
reductions and delta application, conveyance release, the coarse vertical passes, working-state and
origin collection in the solver, and in the runtime the key construction, carrier naming and trace
installation. A numeric batch numbers its events from the position of each key among its sorted
keys, not from the ordinal map, so it is the only issuer of hydrology addresses in its tick and
anything else is refused (`causal_ledger/tests.rs`,
`one_dense_hydrology_batch_is_committed_in_a_tick`). Edge traces are installed in one merge pass.
Witnessed ticks keep the serial forms.

Parts have a fixed size or are whole chunks, so where the work is cut does not depend on the number
of workers. `v10_reference.rs` now pins a 25-chunk world, large enough to be cut in several parts;
its value was computed by the serial code before this change.

Measured with `examples/field_scale 32 32 <workers> 8 64` (1,048,576 cells, release, Ryzen 9
7950X3D, one run each):

| Workers | Median, ms | p95, ms | Peak resident, GiB |
| --- | --- | --- | --- |
| 1 | 1920 | 2131 | 3.42 |
| 8 | 811 | 949 | 3.67 |
| 16 | 735 | 877 | 4.19 |

The continuation root after the 72 ticks is the same for all three. On 8 workers every number of the
two W1M rows of the gate table holds: p95 949 ms against 1.0 s, 2.37x over one worker on the median
and 2.25x on p95 against 2x, one worker's p95 2.1 s against 4.0 s, peak 3.67 GiB against 4. On 16
workers the peak is over the limit: with `MALLOC_ARENA_MAX=8` the same run peaked at 3.67 GiB, so
the excess is memory glibc keeps in its per-thread arenas. 8 workers is the reading the gate is
claimed for.

Growth shape and history age were read from the same build
([evidence](../docs/performance/evidence/performance-redesign/p8d-scale/README.md)): one worker's
time per cell or edge grows 1.27x from 81 to 1,024 chunks (budget 2x), and opening a small world
after 10,000 ticks costs what it costs after 100 (p95 ratio 1.00, budget 1.25, identical reads).

Two more gate rows read from the same evidence directory: one runtime summary after every tick of
the nine-chunk session costs -0.1% on the median of nine rounds (budget 5%, roots equal), and against
`e0a35b9` the V9 path is 3.0% (W0) and 1.3% (WA) slower (budget 10%) while V10 takes 2% and 4% of its
time.

Still open of P8's text: a single simulation executor owning the runtime, varied part sizes and
reversed input enumeration under stress, and the CPU, allocation and NUMA report.

### P3i execution (2026-12-29)

A page object now holds its payload as one zstd frame (level 1) when that is shorter, under codec 1;
raw objects written earlier still read. The page digest is of the payload, so no digest or root
moves. Decompression is bounded by the page payload limit. Tests: a repeating page is stored in under
a quarter of its size; no truncation or flipped byte yields another page; a frame that expands past
the bound is refused. `zstd` and `zstd-sys` came from the local registry cache.

Measured once on wet 9-chunk pages after 40 ticks, release: 4.69 MB of payload stored in 0.70 MB,
5.6 ms to encode and 3.7 ms to decode. Pages are encoded when a checkpoint is written, not for the
per-tick root.

### P3j execution and P3 status (2026-12-29)

`page_store_scale` writes and reads back a page set 4 MiB larger than the legacy 256 MiB envelope
bound. It is a test of the page store alone; a world that large waits for P9.

Open in P3: value and origin pages for domains other than hydrology, and therefore the physical
root; change tracking, so every page is still encoded to learn which changed; and the scratch bound,
because `continuation_pages` still builds the whole page set in memory before the store takes it.

### P5c execution (2026-12-29)

`witnesses_are_the_events_the_full_audit_records` compared kinds, cause counts and target names. It
now requires each witness to equal the fully recorded event: address, phase, kind, causes as
addresses and effects with their fingerprints, over the production loop, a wet and a rained-on
world for six ticks and nine wet chunks for two. RED on the wet world at tick 2: the witness of a
coarse process targeted node 3 and the record node 797 (D40).

### P5d execution (2026-12-29)

`DurableSession::evidence(tick, cancel)` and `Runtime::advance_tick_evidenced` return a
`TickEvidence`: hydrology transfers with requested, accepted and unaccepted amounts, thermal
transfers with rejected injections and material intake, both conservation receipts, boundary
records and the three material surface transitions (`runtime/src/causal_ledger/evidence.rs`). Every
reference is an `EventAddressV1`; no handle leaves the replay. The claims are translated at the end
of the witnessed tick, before unused handles are collected, because collection keeps only what a
later tick reads. Hydrology notes which events its receipts' proposals became while the tick is open.

Evidence: over the four worlds of P5c the claims equal what a FullAudit session retains, field by
field and with its handles turned into addresses, and every kind of claim is compared at least once,
refused water among them. A cell's last change of the tick is one of the events named for it or the
settlement citing one; pairing receipts with events in reverse order fails the test. Archive answers
equal live ones over eight ticks and carry the journal's commit root.

A tick's evidence is complete, so a claim it does not list did not happen in that tick. Not recorded
by any producer, and therefore not answered: a demand of zero, and forcing that was never scheduled.
Still open in P5: ranges, caching, job deduplication, observer access to evidence, and the coverage
of long ancestry, branch prefixes and subjective-time queries.

P6b: `history evidence --tick N --limit K` prints the claims of a tick, at most `K` of each kind with
their totals, both balances and the commit root (`causafera-cli/src/history/evidence.rs`). The test
drives the binary: the events its heat claims name are events `history tick` lists, under the same
commit.

P6b is `66d6d56`; the full release suite passed with it (1346, 0 failed, 6 ignored).

### P5e execution (2026-12-29)

`DurableSession::replay(from, through, cancel, visit)` hands the witnesses and evidence of every tick
of a range to `visit` in order, restoring one checkpoint for all of them instead of one per tick
asked. `ReplayOutcome` states the last tick handed out and whether the range was completed, stopped
by the visitor or cancelled. The journal is read before the replay starts and is not held while it
runs.

Evidence (`history_queries`): over a ten-tick session with a three-tick checkpoint interval, three
ranges, within and across intervals, give what the per-tick queries give; early stops and
cancellation report the last tick visited; ranges outside the journal are refused.

### P6c execution (2026-12-29)

`DurableSession::replay_job(from, through)` reads the journal entries of the range once and returns a
`ReplayJob` that owns them and a handle to the page store; `run` needs neither the session nor the
runtime lock, and `replay` is a job run at once. This is the job a V10 observer query is to be
answered by. Evidence: a job taken at tick ten and run on a second thread while the session commits
four more ticks gives what `replay` gives for its range.

### P6d execution (2026-12-29)

A V10 session draws its lattices through `observer_scoped_field_raster` (`Runtime` and
`DurableSession`), which returns the legacy lattice with each cell's last change named by
`EventReference` (`runtime/src/field_raster.rs`, one drawing for both views). On the wire it is
`QueryKind::ScopedFieldRaster` with a table of distinct events and one index per cell
(`observer-wire/src/protocol/scoped.rs`); `ProtocolHandler::for_continuation` advertises only that
kind, and a legacy query of a V10 session stays refused.

Evidence: over a mana world and a wet one, every lattice of every active chunk and field equals the
V9 one without its trace fields, and every named event has the tick of the V9 event it stands for;
reversing the cell events fails the test. Wire tests round-trip repeated, absent and genesis events
and refuse trace fields, a short event list and an index past the table.

The TypeScript codec and the desktop application do not use it: the application runs V9 sessions.
Still open in P6: V10 world summary and explanation views, `upgrade-to-v10` with its proof, and
summary provenance.

### P6e execution (2026-12-29)

`upgrade-to-v10 --source <bundle> --path <new>` (`runtime/src/upgrade.rs`) copies the bundle, opens
the copy with the V9 reader, addresses every event the state names and writes that state as the first
commit of a V10 journal at the bundle's last tick, with a proof: a digest over the source's files,
the fork tick, the count of inherited references and the first commit root. `history event` answers
`legacy` for an inherited address, `parents` lists inherited causes apart and `children` searches
from the fork.

Evidence: over the production loop and a wet world, the upgraded session equals the uninterrupted V9
run section by section at the fork and at every later tick, inherited references naming the V9 tick,
kind and number and later ones the addresses of a full V10 run; descent from the mana anchor agrees
with a walk of the V9 history for every named event; the source's files are unchanged. A planted
fault in the descent flags survived the section comparison and is caught by the direct one. `archive
verify` refused the first upgraded history: the chain check required tick zero.

Not established: the upgrade verifies the checkpoint, the replayed tail and every record it reads,
not every segment of the bundle; only V9 bundles are accepted, not the V8 single-file snapshot, which
`resume --migrate-to` turns into a bundle first. No test covers a bundle that lost ticks, a source
written during the upgrade, or a large bundle.

### P9b execution (2026-12-29)

RED: `tests/active_region_recipe.rs` did not compile (no `Rectangle`, `ChunkRectangle` or
`InvalidActiveRegion`). Then, at 300 chunks, it failed in turn on 256 bootstrap stage targets and 128
hydrology chunks; at 1024 chunks on the 200 MB V9 hydrology section bound at genesis.

A centred rectangle writes the same pages as `Area` apart from the recipe page. An off-centre one
across negative coordinates resumes to the same root. `chunk_lanes` is linear over XOR, and no
element of its kernel is the difference of two admissible coordinates, so no two chunks of a chart
that a rectangle may name share a hash; hydrology object numbers are dense ordinals, and mana cell
identities are still checked for uniqueness at genesis.

Measured once each, release, unaudited V10, wet, one forced chunk, 7950X3D, one worker: 64 chunks
about 0.18 s a tick and 0.33 GB peak; 256 chunks about 0.9 s and 1.2 GB; 1024 chunks (1,048,576
cells) bootstrap 3.9 s, ticks 5.2, 4.5, 4.2 and 3.8 s, 5.4 GB peak, 544 MB of uncompressed pages in
0.3 s. A 1024-chunk world resumed from its pages in 4.4 s and advanced to the same root. These are
feasibility readings, not a benchmark campaign.

Full release workspace suite (skipping the thousand-tick case): 1364 passed, 0 failed, 6 ignored;
hydrology boundary audit 6 pass; workspace clippy with `-D warnings` clean. Not run: a debug-profile
suite, `xtask ci`, pnpm checks, `cargo deny`.

Still open in P9: activity counters and workloads, the zero-state certificate and wake-ups, region
growth (a rectangle is fixed for the life of a world).

### P9c execution (2026-12-29)

Dry and sparse cases on sloping ground with an open perimeter, fine and coarse, were added to the
numeric/witnessed oracle and passed before the change. The substage oracle then caught a first
version that also dropped empty exterior-face demands from the pending exports. Not counting the
refused demands turns three oracle tests red; reading the wrong bucket in the block check turns
`v10_dry_wake` red at the tick the forcing arrives.

A V10 tick reports `hydrology.cells`, `hydrology.demands_on_empty_donors`,
`hydrology.blocks_skipped_empty` and `hydrology.transfers_moved` through the cost counters.

Measured once each, release, 256 chunks, one worker, steady ticks: dry about 276 ms before and 180
after (`route` 147 to 71 ms, `coarse_vertical_pass` 80 to 58); wet not slower. Workers on the
1,048,576-cell wet world, ticks three to six, twice each for 1 and 8: 3.1 to 4.2 s with one, 2.4 to
3.5 s with eight, sixteen about as eight.

Full release workspace suite (skipping the thousand-tick case): 1367 passed, 0 failed, 6 ignored;
hydrology boundary audit 6 pass; workspace clippy with `-D warnings` clean.

### P9d workload acceptance and P9 status (2026-12-29)

`v10_dry_wake` now holds the witnessed and unaudited paths to equal roots on every tick for a wet
world, a wet world in which every fifth cell starts dry and passes nothing sideways, and a dry world
a forcing front enters. On the 1,048,576-cell wet world the counters read 2.98, 2.60, 2.35 and 2.35
million transfers moving water in ticks one to four: the run is active, not dormant. Focused test
and clippy only; no runtime source changed.

Not done in P9: bootstrap is not streamed (a million-cell world is built in memory, 5.4 GB peak and
about 7 GB when a second copy is resumed beside it), a rectangle cannot grow during a world's life,
and there is no certificate beyond the empty donor and empty block.

### First W9 reading of the V10 durable session (2026-12-29)

`DurableSession` on the nine-chunk conductive wet recipe (`hydrology_benchmark_config(1, Area,
true, true)`), checkpoint interval 64, on the local NVMe filesystem, release, ticks 1 to 100 with
cold start included, two runs of each durability, which agreed to 0.01 s:

| Gate | Budget | EveryTick | GroupCommit |
| --- | --- | --- | --- |
| 100 ticks | <= 3.0 s | 1.68 s | 1.51 s |
| Per tick p95 (median) | <= 30 ms | 20.0 (16.2) ms | 18 (14.4) ms |
| Final save | <= 500 ms | 82 ms | 84 ms |
| Clean saved-head open | <= 1000 ms | 29 ms | 30 ms |
| Directory after 100 ticks | <= 64 MiB | 1.6 MiB | 1.6 MiB |

One GroupCommit run of 1000 ticks: 13.2 s, p95 14.8 ms, 9.5 MiB (budget 128 MiB). The largest tick
of each run, 90 to 96 ms, was not attributed. This is two runs on a machine that had just been
loaded, not the protocol's repeated campaign: no confidence intervals, no peak memory, no query,
observer or zero-old-history-read measurements. The executor package is not counted in the bytes.

### P9e resolution plan memory (2026-12-29)

After four ticks a 256-chunk world held 836 MB of heap against 168 MB after bootstrap. The two
largest holders were the kept resolution plan, two maps with a constitutive key of some hundreds of
bytes for each cell, and the causal handle table, one growing vector. RED:
`a_resolution_plan_holds_few_bytes_for_each_coarse_cell` found 817 bytes a cell. The plan now keeps
each distinct key once, groups as runs over one member list and four bytes a cell for the reverse
index, in the same order.

Measured once each, release, six ticks, before then after: 1024 chunks peak 5.4 then 3.87 GB and
resident 4.6 then 2.9 GB; 256 chunks peak 1.2 then 1.0 GB. Tick times were not slower. The peak of
the 1,048,576-cell world is inside the 4 GiB budget; the steady figure is still near 2.8 KB a cell
against about 1 KiB asked. Not reduced: the handle table.

Full release workspace suite (skipping the thousand-tick case): 1368 passed, 0 failed, 6 ignored;
hydrology boundary audit 6 pass; workspace clippy with `-D warnings` clean.

### P8 reading after the warm-up, 1,048,576 cells (2026-12-29)

The readings above took ticks three to six of the million-cell world. Resolution levels climb for
about the first five ticks and each change rebuilds the whole plan (about 800 ms), so those ticks
were warm-up; once levels hold the plan costs 9 ms. Ticks nine to sixteen, release, one run each:

| Workers | Tick, ms |
| --- | --- |
| 1 | 2408 to 2841, mostly 2.4 s |
| 8 | 1886 to 2234, mostly 1.9 s |
| 16 | 1854 to 2197, mostly 1.86 s |

The single-worker budget of 4 s holds; the 1 s budget on 16 cores and the 2x parallel gain do not.
One steady tick at 16 workers: lateral routing 612 ms (parallel demands, serial reduction and
application), handle anchoring 303, conveyance 269, coarse vertical passes 254, mana 87, installing
traces 85, everything else under 75 each. The gate stays unresolved and workers off by default.
Reaching it needs the vertical and conveyance passes and the handle commit made parallel, which no
single change delivers. The cost profile now names `hydrology.plan`, `hydrology.anchor` and
`hydrology.install`.

### P5f execution and query gate readings (2026-12-29)

A replayed tick is an audited one, and numbering its events parents first and then by key was the
largest cost that V10 alone paid: the batch was keyed by cloned keys in ordered maps and sets.
`commit_dag` now sorts in place and `commit_in_key_order` works on positions, with the same numbering
and the same refusals (`causal_ledger/tests.rs`,
`a_batch_is_numbered_parents_first_and_then_by_key`). An audited replay tick of the W9 session fell
from about 380 ms to about 290 ms (eight ticks, 3.1 s to 2.4 s). Full release suite: 1369 passed,
0 failed, 6 ignored; the hydrology boundary audit 6 of 6; workspace clippy clean.

Query gate readings, one machine, release, a W9 session of 127 ticks at interval 64, taken before
this change (a few samples each, so none of them is a p95):

| Gate | Target | Reading |
| --- | --- | --- |
| Cold witness page, 63 replayed ticks | <= 3 s | 1.17 to 1.37 s |
| Job acknowledgment | <= 50 ms | 0.12 to 0.15 ms |
| Cancellation after a safe slice boundary | <= 100 ms | checked before every replayed tick; request to return took 250 to 420 ms, up to one audited tick |
| Heavy inspection, one looping replay worker | <= 20% | 6.7% and 11.6% |
| Cached historical page | <= 50 ms | **fails**: there is no cache, a repeated query takes about 1.17 s |

A tick far from its checkpoint costs what the cold page does (tick 100: 0.84 s); `event` took 1.26 s
and `parents` over a 64-tick budget 2.5 s. Still open in P5: the bounded page cache, job
deduplication, long ancestry, branch prefixes and subjective-time queries, and observer access to
evidence.

### P5g execution: the bounded replay cache (2026-12-29)

A tick replayed and verified against its commit is kept in the session, under the commit's root,
which chains to every earlier commit and so names one tick of one history
(`runtime/src/historical_replay/cache.rs`). `witnesses`, `evidence`, `event` and `parents` answer
from it, with `replayed_ticks` at zero; `cancel` is still asked once. The limit is the plan's
256 MiB of what the kept vectors hold (allocator overhead is not counted), is set by
`set_history_cache_limit`, and lets the tick asked about longest ago go first. Nothing is written to
disk. A query budget counts a kept tick like a replayed one, so what an answer covers does not depend
on what is held. `replay`, replay jobs and child searches neither read nor fill the cache.

RED first: `a_tick_asked_again_is_answered_without_replaying_it` replayed two ticks on the second
question. Evidence: `history_queries` 12 of 12, including eviction order, the bound, a limit of zero
and equal answers after a tick was let go.

On the W9 session of the P5f readings (one machine, release, 100 repeats each): a cold witness page
of 28,175 events took 1.09 s and held 16.9 MB; repeated, the witness page was p95 1.97 ms, evidence
0.50 ms, `event` 0.01 ms, `parents` 0.10 ms. **The cached historical page gate (p95 <= 50 ms)
passes** for a whole tick's witnesses. Paging witnesses within a tick to 256 records is not
implemented; neither is job deduplication.

### P5h execution: paged ancestry (2026-12-29)

`parents` answered one step. `DurableSession::ancestry` and `more_ancestry`
(`historical_replay/ancestry.rs`) return everything behind an event, itself included, newest tick
first, with the genesis, legacy and unreachable causes the walk reaches named once. A cause is never
later than its effect, so the walk goes backwards and does not return to a finished tick. A page is
bounded by rebuilt ticks and returned events; its cursor is pinned to the commit of the asked
event's tick and refused by another history. The cursor holds the reached and unreturned addresses
in memory and grows with them. `causafera history ancestry` prints the first page.

RED first: the test did not compile, and the command line test failed. Evidence:
`ancestry_pages_through_everything_behind_an_event` compares every page with a watched run, over
four budgets and several checkpoint intervals.

### P6f execution: the V10 world projection (2026-12-29)

`observer_scoped_world_snapshot` (`runtime/src/scoped_views.rs`) is the legacy world projection with
every trace field renamed to a one-based position in an ascending table of the events cited,
`ScopedWorldSnapshot` under query kind 6 on the wire. The raster draws events from the same naming.
The walk over trace fields destructures every item type without `..`, so a new field must be
classified.

A V10 tick without an audit takes the numeric path, which keeps no record of what moved. The answer
says so with `audited: false`: the thermal, water and surface exchange lists are then absent, and a
surface change names no mana transition. A durable session is such a session; `evidence` replays a
tick. Filling the live projection by replay was rejected, because polling must not replay.

Evidence: `a_scoped_world_is_the_legacy_world_with_addresses` compares it with V9 field by field over
six ticks of a material-loop and a wet world, with and without an audit, events compared by tick;
all seven lists are non-empty somewhere. Wire tests round-trip it and refuse a position outside the
table.

Still open in P6: the V10 summary and explanation views, the TypeScript codec and desktop
application and summary provenance.

### P6g execution: the V10 runtime summary (2026-12-29)

`observer_scoped_summary` answers `ScopedRuntimeSummary` under query kind 7: the legacy summary with
trace fields renamed as in P6f, the continuation root in place of the legacy digests (schema zero,
neither digest computed), `causal_trace_count` and `latest_trace` zero because V10 numbers no events,
and `counted_from_tick`. The activity counters are not part of the continuation, so a resumed session
counts them from the tick it restored.

A durable session now keeps the root of its last commit, so `continuation_root` and the summary no
longer encode the whole state to name it. Dependency traces are sorted after renaming, the wire
taking them ascending only.

Evidence: `a_scoped_summary_is_the_legacy_summary_with_addresses` compares it with V9 for both
worlds under both audit taps, activity counters included, round-trips it and the world projection
through the wire, and checks a resumed session; `a_summary_carries_the_root_of_the_head_commit`
covers a reopened durable session.

Still open in P6: explanation views, the TypeScript codec and desktop application, and the untested
upgrade cases P6e lists. (P6f and P6g first listed `upgrade-to-v10` itself as open; P6e had done
it.)

### P6h execution: upgrade refusals (2026-12-29)

Two refusals the P6 acceptance names had no test. `an_upgrade_refuses_a_moving_source_and_a_damaged_proof`
writes to the source between the copy and the comparison (a file appearing and one disappearing),
through a hook `upgrade::upgrade` now takes, and alters every byte and the length of a proof. Both
behaviours already held. With the comparison removed the test fails on the first case. A bundle that
lost ticks was tested afterwards
(`an_upgrade_refuses_a_bundle_that_lost_ticks_until_it_is_resumed`): it is refused, opening and
saving does not clear it, and one resumed tick does, so the refusal now says to run at least one. A
large bundle and segment-by-segment verification of the source remain untested.

### P6i execution: V10 explains its water (2026-12-29)

`DurableSession::hydrology_explanation(scope, cancel)` answers the claims
`Runtime::observer_hydrology_explanation` makes, after the head tick, from the head state and
replayed evidence: storage, every applied forcing record (the tick that applied it is replayed),
conservation and transfers. The report's `evidence_traces` are positions in a table of
`EventAddressV1` returned with it, so no number passes for a `TraceId`. The test compares every
claim's schema, value, confidence and comparison with V9 over the same world, whole and by chunk.

V9 pages transfer evidence by key bytes, and the key ends in the transfer index written
little-endian. Past 256 transfers its first page of 64 is therefore indices 0, 256, 512 and so on,
not 0–63. V10 reproduces that selection: which transfers a report names is part of the Explanation
output, and changing it is a versioned change to make for both formats or neither.

Cost: one replayed tick for the head and one per distinct tick that applied a forcing record, each
from its nearest checkpoint, so a schedule of many records far apart makes the question slow. It
takes `cancel`. The other V10 views (material-surface loop, the two thermal ones, bootstrap record)
and a command for this one are not written; V9 has no command for it either.

### P6j execution: heat, founding and the surface loop (2026-12-29)

`DurableSession` now also answers `thermal_conservation_explanation`, `bootstrap_record_explanation`
and `material_surface_loop_explanation`, each tested against V9 the way P6i is. The founding claims
read the head state; the heat claim replays the head tick.

The surface loop reads a window of 128 transitions that V9 keeps in its state and V10 does not keep
in its continuation. It is replayed: the last 128 ticks, then further spans until a mana effect on
the surface is found, so the transition described is the one V9 describes. A native history followed
back to tick 1 also takes the founding's transitions, from a founding rebuilt from the recipe (the
only transition of a world nothing has touched is one of these). The same eviction rule is applied
to what was collected.

Where this differs from V9:

- The window's start. In the 140-tick, 16-actor test V9 still holds mana-affected transitions from
  tick 2, which its eviction keeps before all others; V10 reports the start of what it replayed.
  Every other claim is equal. Matching it exactly would take a replay of the whole history, or the
  window in the continuation, which is a versioned format change for one number.
- An upgraded history has no founding to rebuild and no replay before its first tick, so a question
  whose answer lies there is refused as missing history. No test covers this.
- The gate claim is unknown where V9 might still hold an older gate transition of the surface from
  before the replayed spans.

Cost: at least 128 replayed ticks (fewer in a shorter history), all of history when the surface has
never felt mana. Not measured on a large world. Still unwritten: the two material-surface thermal
views, the views of an earlier batch (`..._for_batch`, `..._for_trace`), and commands for any of
them.

### P6k execution: surface heat and earlier batches (2026-12-29)

The remaining V9 explanation entry points have V10 counterparts:
`material_surface_thermal_explanation` and `..._for_event`,
`thermal_conservation_explanation_for_batch` and `hydrology_explanation_for_batch`, each compared
with V9. An earlier tick is named by an event address where V9 takes a `TraceId`; an address no
replayable tick holds is answered `unknown`.

A V10 question is refused where V9 would refuse to answer in part, and answered where V10's answer
is whole. A water batch of more than 64 transfers is refused as `HistoryQueryPartial`, as V9 does.
A heat batch is not refused past V9's page of 256 transfer records: V10 reads all of the tick's
transfers. The surface-heat window is a plain 128-entry queue, so V10 reproduces it exactly from
replayed spans, unlike the loop window of P6j.

Not tested: `for_batch` and `for_event` on addresses of another kind or of an upgraded history's
legacy ticks. No command prints any explanation; V9 has none either.

### P5i execution: witness pages within a tick (2026-12-30)

`DurableSession::witness_page(tick, after, limit, cancel)` returns up to `limit` witnesses in
address order with the tick's total and the address to continue from. A committed tick does not
change, so the address is a stable cursor; one from another tick is refused. `history tick` takes
`--after` and prints `next`. The page is cut from the kept tick, so only the first one replays.

RED first: neither the method nor `next` existed. Evidence: `history_queries`, `history_cli`.

### P6l execution: upgrading a segmented bundle (2026-12-30)

`an_upgrade_checks_every_sealed_segment_of_its_source` upgrades a bundle of 12 wet ticks, about
50 MB in six sealed segments, then alters one byte in each segment in turn: every time the upgrade
is refused, the source is left as it was and the destination holds nothing. The behaviour already
held. With the open-time segment identity check removed every case is still refused, so the test
shows the refusal and not which check makes it. This closes what P6h left untested; a bundle of
many gigabytes has not been upgraded. Runtime library tests: 222 passed, 0 failed, 2 ignored.

### P6m execution: the V10 observer protocol (2026-12-30)

`QueryKind::ScopedExplanation` (8) answers a V10 explanation: the report as the legacy kind carries
it, then the events its claims cite. A continuation handler advertises it beside 5, 6 and 7. The
encoder refuses a citation past the table and a table that is not strictly ascending. The TypeScript
package decodes all four scoped kinds and checks positions as the Rust decoders do; before this it
decoded none. The desktop application still runs V9 and uses none of them.

`AddressedExplanation::event_references()` turns the runtime's addresses into the protocol's, so
every explanation in `history_queries` is also encoded: a table the encoder would refuse as out of
order fails there.

RED first on both sides. Evidence: the wire crate's tests, `test-observer-scoped-decoder.mjs` (5),
the proto schema audit and the three older decoder audits, `pnpm typecheck`.

Checkpoint `6c25fd7`. Full release suite: 1396 passed, 0 failed, 6 ignored; boundary audit 6/6,
scoped decoder 5/5, clippy `-D warnings` and `cargo fmt --check` clean.

### P6n execution: the rest of the P6 acceptance tests (2026-12-30)

Three tests, no change of behaviour; each passed when first run.

- `a_v10_session_is_the_same_under_every_observer_locale`: under each of the five locales the
  explanation a client is given and the root after the next tick are byte for byte the same.
- `a_journal_of_another_executor_is_refused`: under another event registry or another world's recipe
  the directory does not open; the same pages and identity written again do.
- `the_compared_loop_run_reaches_from_contact_to_action`: the run that
  `a_v10_run_of_the_production_loop_matches_v9` compares tick by tick (causal trace and the actors'
  subjective state included) reaches contact, mana's effect on the touched surface, perception, a
  subjective scene and a committed action. The equality is therefore of that chain and not of two
  idle runs.

Checkpoint `95c2498`. Runtime library tests 223 passed, 0 failed, 2 ignored; `durable_session` 17/17;
`history_queries` 22/22; clippy `-D warnings` and `cargo fmt --check` clean. Test files only, so the
full suite was last run at P6m.

### P3n execution: unchanging pages between roots (2026-12-30)

`continuation_root` keeps the digests of the registry and ground pages (`continuation_pages/kept.rs`)
and `HydrologyField::with_cells` shares the ground between ticks (D57). RED:
`a_root_keeps_the_digests_of_pages_that_cannot_have_changed` counted no kept page, then one (the
registry) until the ground stopped being copied. It also holds each root equal to the root of the
pages written in full, before and after a resume.

On the wet 16 by 16 chunk world with 8 workers a root fell from 36 ms to 20 to 23 ms and a tick from
207 to 221 ms to 191 to 197 ms. Live heap fell by 88 B per cell, to 919 B at 262,144 cells and 914 B
at 1,048,576, and the peak within a tick from 2,413 to 2,325 B per cell on the million-cell world.
There `field_scale 32 32 8 8 64` reads median 831 ms, p95 933 ms and peak resident 2.51 GiB (835, 933,
2.70 before), with the continuation root unchanged. One run of each, other programs running.

With D49 (no value pages for other domains) and P3k (scratch bound) this leaves nothing of P3's
text open.

`RuntimeState::kept_digests` is classed as a derived cache in both inventories and in RFC-PERSIST-002.
Full release suite: 1429 passed, 7 ignored, and the one test that read the RFC table before its row
was added; the runtime library tests then passed 230, 0 failed. Clippy `-D warnings` and `cargo fmt
--check` clean.

### P6o execution: explanations as jobs (2026-12-30)

`ExplanationQuery` names one question and `ExplanationJob` answers it (D56). New tests:

- `an_explanation_job_answers_for_the_head_it_was_taken_at`: every form of the question, on a
  watered, a sparse and a contact world, founded and resumed and under group durability. The jobs are
  taken at one head, the session commits seven ticks, and they run on another thread while it commits
  seven more. Each answer or refusal equals what the session gave at that head.
- `a_job_about_a_surface_the_world_does_not_have_is_refused_when_taken`.
- `a_reader_keeps_the_head_it_was_taken_at_while_the_writer_appends` (persistence).
- `an_analysis_describes_the_tick_it_was_asked_at_however_far_the_run_has_gone` (desktop). It found
  that a reset during an analysis removed the history under it; a job now keeps the directory until it
  is done, and the answer for a replaced session is refused.

The frontend recorded the tick an analysis described when the answer arrived; it now records it when
asked. That line has no test of its own (the store has no harness); typecheck, lint, build and the
render smoke pass.

Full release suite: 1427 passed, 0 failed, 7 ignored; clippy `-D warnings` and `cargo fmt --check`
clean; audit source tests 89 pass with the six that fail on this machine for unchanged files.

### P3k execution: pages go to the store as they are written (2026-12-30)

The page set was built whole in memory before the store or the root took it. On the wet 32 by 32
chunk world it is about 520 MiB. Now each page is handed on as soon as it is encoded: `PageStore`
has a writer that takes one page at a time and names the set at the end, and the durable commit, the
continuation root and `save_continuation` use it. Two sections that were still large on their own
are cut as they are written, the hydrology registry (about 75 MiB) and the spatial section, whose
terrain carriers are also no longer copied out of the state first.

Measured with a counting allocator around one call on that world, release, one run each, zstd's own
C allocations not counted:

| Call | Scratch before | With pages handed on | With both sections cut | Time |
|---|---:|---:|---:|---:|
| `save_continuation`, first write | not measured | 66 MiB | 10 MiB | 1,090 ms |
| `continuation_root` | not measured | 66 MiB | 10 MiB | 388 ms |

`page_scratch` holds the bound on 81 chunks: before the change one save held 44,879,423 bytes for
43,220,690 bytes of pages (RED), and now both calls stay under 16 MiB. Page bytes and roots are
unchanged (`v10_reference`).

The other sections are still copied out of the state and encoded whole. On this world they are small
(all under 2 MiB); a world in which mana or thermal fields are resident everywhere would need the
same treatment for them. Opening still holds the whole page set, which the clause does not cover.

Checkpoint `d0fbfaf`. Full release suite: 1400 passed, 0 failed, 6 ignored; boundary audit 6/6,
clippy `-D warnings` and `cargo fmt --check` clean.

### P3l execution: physical roots (2026-12-30)

`Runtime::physical_roots` and `DurableSession::physical_roots` (`physical_roots.rs`), printed by
`create`, `open` and `resume` as `physical=`. RED first: the CLI lifecycle test found no `physical=`
field. Tests: V9 and V10 of the loop and wet worlds give equal roots; pointing a surface at another
event of the same history moves the continuation root and no physical root; a changed surface
condition moves the material root alone; a mana source differs a world from its control in mana and
not in terrain.

What is still open in P3: change tracking, so every page is still encoded and hashed to learn which
changed. On the million-cell world about a third of the page bytes (substrate, registry, terrain)
never or rarely change; the rest changes every wet tick.

Checkpoint `46819f7`. Full release suite: 1404 passed, 0 failed, 6 ignored; boundary audit 6/6,
clippy `-D warnings` and `cargo fmt --check` clean. The first run of the suite failed
`every_production_digest_site_is_counted` on the new module; its two digests are now counted.

### P3m execution: page encoding on the field workers (2026-12-30)

The W1M row asks for p95 <=1.0 s, and the measurement protocol keeps durability on. P8d read the
gate from a session held in memory. Measured with `DurableSession` on the NVMe disk, wet 32 by 32
chunks, 8 workers, 64 ticks per row, it did not hold:

| Build | Durability | median | p95 |
|---|---|---:|---:|
| before | group (first window) | 1,216 ms | 1,400 ms |
| before | every tick (second) | 1,087 ms | 1,211 ms |
| after | every tick (first window) | 948 ms | 1,138 ms |
| after | group (second) | 792 ms | 914 ms |
| after | every tick (third) | 793 ms | 917 ms |
| after | group (fourth) | 794 ms | 907 ms |

The windows follow one world after three warm-up ticks, so the first is its early transient in both
builds. One sample each, on a desktop with other programs running (load average 3 to 6 of 32): a
diagnostic, not the repeated campaign of P11. The steady windows are within the gate and the first
is not. The same build's heaviest tick is about 8 s, the checkpoint every 64 ticks, which writes
and syncs every changed page; p95 does not see it.

The change: values, origins, substrate and edges of each chunk are encoded and hashed on the field
workers, at most 16 chunks held at once, and handed to the sink in the same order. Hydrology's part
of a commit fell from about 518 to 232 ms. One save on that world holds 13.1 MiB beside the state
(limit 16). Page bytes and roots are unchanged (`v10_reference`, `v10_workers`).

Checkpoint `e7ec879`. Full release suite: 1404 passed, 0 failed, 6 ignored; boundary audit
6/6, clippy `-D warnings` and `cargo fmt --check` clean.

### P11 execution: the campaign (2026-12-30)

[Evidence](../docs/performance/evidence/performance-redesign/p11-campaign/README.md), source
`82c3a13`. W9: 100 ticks in 1.37 s with p95 16 ms, save 87 ms, open 31 ms, 1.6 MiB on disk and 9.5
MiB after 1,000 ticks. W1M with 8 workers: p95 914 to 918 ms from tick 65 on; 1.87 s over ticks 1
to 64 and 1.08 s over ticks 6 to 57, so the row is met on a warmed world only. Parallel median ratio
0.40, growth per cell 1.2x, peak 3.67 GiB after bootstrap. Continuation and physical roots agree
across samples, durability modes and worker counts.

It is three samples a case (five for W9) on a desktop with load 1 to 3, not the twenty windows of
the protocol, and WA, WH and WS are not in it. P11 stays unchecked for those, for the from-genesis
million-cell window and for D45.

### Validation of the branch head (2026-12-30)

After the campaign: `cargo fmt --check`; clippy `-D warnings`; the workspace tests in release (1404
passed, 0 failed, 6 ignored) and in debug (1405 passed, 0 failed, 6 ignored); `xtask ci`; `pnpm
lint`, `typecheck` and `build`; the entry-point audit; `git diff --check`. The first `xtask ci` failed:
`subject_walk` overflowed a `u16` multiplication that only a debug build reports, since P8b; fixed
in `97e984d`. `run-source-tests` fails six tests on this machine and was not fixed: five need `omo` on
`PATH`, one refuses the digest of the local `cargo`. The branch does not change those files.

Where the young world's time goes (profile of the first twelve ticks, one run, same build):

- ticks 2 to 5 rebuild the whole hydrology resolution plan (`hydrology.plan`, about 860 ms a tick
  against 5 ms otherwise), because the plan is cached for one set of chunk levels and the levels
  still move; the build is serial over every coarse cell;
- ticks 1, 5 and 9 also pay `continuation.collect_handles`, about 100 to 120 ms, which recurs
  through the run and lifts the p95 of ticks 6 to 57 above 1.0 s;
- lateral routing and anchoring cost more on the first tick (556 and 268 ms against 260 and 120).

Removing the plan rebuild alone would leave ticks 2 to 5 near 1.0 s, so passing from genesis needs
a plan built per chunk on the workers, a cheaper handle collection and some margin besides. Not
done.

### P8e execution: the resolution plan is built on the workers (2026-12-30)

`HydrologyResolutionPlan::build_with` walks each coarse chunk on the field workers
(`domains/src/hydrology/plan_keys.rs`), then numbers the constitutive keys by sorting the places
they are held in, not the keys, and sorts the cells on the workers. `build` is the same function on
one thread. The plan, its groups and the first error are what they were:
`domains/tests/hydrology_plan_workers.rs` compares 1, 2 and 8 threads.

On the million-cell world with 8 workers (ticks 2 to 5, one run of temporary timers, same machine):
`hydrology.plan` about 860 ms before and 230 ms after; those ticks about 1.9 s before and 1.25 s
after. Heterogeneous ground gives almost as many distinct keys as cells, so the merge is not small:
the first form of this change, which sorted the keys themselves on one thread, was slower than the
serial build (about 1.0 s) and was not kept. Still above the 1.0 s gate from genesis.

`cargo test --release -p causafera-domains -p causafera-runtime`: 838 passed, 0 failed, 2 ignored;
`clippy -D warnings` on the domain crate.

### P8g: the young million-cell world after P8e and P8f (2026-12-30)

P8f (`1a432bd`): handle retention marks handles in paged bits (`core/src/causal_address/marks.rs`)
instead of sorting every name; on this world a state names 5.2 million, and retention fell from
82 to 99 ms to 23 to 58 ms. The plan cache now drops a plan that no longer holds before building
the next one; this did not move the peak resident size.

One sample each of `v10_campaign <dir> w1m group 70 <workers>`, group durability, Ryzen 9 7950X3D
with desktop load:

| Workers | p95, ticks 1-64 | p95, ticks 6-57 | Ticks over 1.0 s in 1-64 | Peak, GiB |
|---|---|---|---|---|
| 8 | 1291 ms | 1042 ms | 16 | 3.98 |
| 16 | 1148 ms | 949 ms | 6 | 4.47 |

The P11 campaign (`82c3a13`, 8 workers, 192 ticks) had 1874 to 1886 ms and 1076 to 1083 ms in the
first two columns and a 3.67 GiB peak. The from-genesis window is **still not met**. The default
stays at 8 workers: 16 breaks the 4 GiB peak. With `MALLOC_ARENA_MAX=8`, 16 workers peaked at 3.70
GiB but ran slower (p95 of ticks 6-57 about 1000 ms), and the runtime cannot set that for itself
without unsafe code. The 8-worker peak of 3.98 GiB is close to the limit; it is higher than the
campaign's, and which change raised it was not isolated.

What remains of ticks 2 to 5 (tick 3, 8 workers, about 1.27 s, temporary timers): lateral routing
278 ms, plan 229, hydrology page encoding 119, conveyance 97, handle commit 93, anchor sort 69,
coarse vertical 70, mana 61, the rest under 45 each. No single cut reaches the gate.

### P8h execution: stress under scheduling (2026-12-30)

P8 item 4. `HydrologyWorkers::stressed` sets how many items a part of a long list takes (the fixed
1<<14 of five call sites is now `part()`), and can run every list of parts, and give every list to
be sorted, last first. `runtime/tests/field_worker_stress.rs` runs a 25-chunk wet V10 world for six
ticks and one witnessed tick under nine schedules (1, 2, 3, 4, 8, 16 and 32 workers; parts of 1 to
all; both orders): every tick's continuation root and the witness bytes equal one thread's. No
order dependence was found. A unit test checks that reversed workers do run last first and still
report the first error in item order.

`cargo test --release -p causafera-domains -p causafera-runtime`: 840 passed, 0 failed, 2 ignored;
`clippy -D warnings` on both crates. Still open of P8's text: the single simulation executor and
the CPU, allocation and NUMA report.

### P8i execution: the processor and allocation report (2026-12-30)

`examples/tick_resources.rs` measures wall time, processor time and allocation traffic of a warmed
tick; [evidence](../docs/performance/evidence/performance-redesign/p8-resources/README.md). On the
million-cell world in memory, 8 workers take 844 ms a tick against 2038 ms for 1 (2.4x) for 1.4
times the processor time, and a tick requests about 5 GiB from the allocator. No affinity is set.
Still open of P8's text: the single simulation executor.

### P11 execution: startup age and inspection gates (2026-12-30)

`examples/open_age.rs` and `examples/inspection_cost.rs`;
[evidence](../docs/performance/evidence/performance-redesign/p11-inspection/README.md). On W9:
opening a saved head takes 32 to 35 ms after 100, 1,000 and 10,000 ticks and reads the same 60
pages (gate 1.25x: met); a cold first witness page 63 ticks past a checkpoint takes about 1 to 1.3 s
(gate 3 s: met); a cached page 0.02 ms (gate 50 ms: met); no stretch between cancellation checks
passed 32 ms (gate 100 ms: met); reading the live read models after every tick costs 0.5% (gate 5%:
met) and one busy replay worker 4.3% (gate 20%: met). Job acknowledgment and explanation jobs wait
for the job form (D48). A replayed tick with witnesses is about 40 times a live one.

### P11 final campaign (2026-12-30)

52 runs at `20489de`; [evidence](../docs/performance/evidence/performance-redesign/p11-final/README.md).
Every W9 gate is met; W1M: p95 0.87 s warmed (D51), 2.03 s on one worker, 0.40 parallel ratio,
3.71 GiB peak, 1.2x growth per cell from W81. Not met: the 1 KiB per cell workspace (D45). Not run:
WH with homogeneous substrate, WL's full query mix, device-write and SQL counters.

### P11 execution: tails, writes and the query mix (2026-12-30)

[Evidence](../docs/performance/evidence/performance-redesign/p11-tails/README.md), source `e3a28ad`.
W81, W256 and W1M over 20 warmed windows each: the W1M gates of the final campaign hold (p95 832 ms
on 8 workers, 2.02 s on one, parallel median 0.39, 1.2x per cell from W81), peak 2.97 GiB after D57.
Device writes, journal rows, pages, processor time and uncached opens are recorded. Job
acknowledgment after D56 is at most 0.45 ms on a 10,000-tick W9 history (gate 50 ms). Read for the
record, no gate: a checkpoint tick of the million-cell world takes 7 to 9 s (TODO-PERF-007), and a
walk longer than the replay cache replays every tick, 67 s for ancestry over 100 ticks
(TODO-PERF-005). Not run: WH with a homogeneous substrate, which no recipe can build.

### P11 execution: the comparison TODO-PERF-004 asks for (2026-12-30)

[Evidence](../docs/performance/evidence/performance-redesign/perf004-compare/README.md), source
`98331f2`: V9 against V10 on W9, 100 ticks, same build and machine. TODO-PERF-004 is closed on it.
`durable_resume_frontiers.rs` closes the one gap found in the required matrix: a world closed at
ticks 0, 1, 2, 3, 7, 8, 9, 31, 32, 33, 63, 64, 65, 99, 100 and eight seeded ones goes on to the roots
of a world never closed, in both durability modes (it passed as written).

### Close-out (2026-12-30)

Every stage in Progress is done and every row of the engineering budgets is met, the million-cell
tick read after warm-up (D51) on eight workers without set affinity (D44).

Validation of `b46c7a9`: `xtask ci` (fmt, clippy `-D warnings`, debug workspace tests: 1435 passed,
0 failed, 7 ignored), the same tests in release (1435, 0, 7), the ignored tests (7 passed),
`cargo metadata`, `pnpm lint`, `typecheck`, `build` and the render smoke (55 checks), the
entry-point audit, the public link check. `run-source-tests` fails six tests here as before (five
need `omo` on `PATH`, one refuses the digest of the local `cargo`); the branch does not change those
files, so they are not reported as passing. `pnpm audit` was not run: no JavaScript dependency
changed.

The advisory check (`cargo audit` on a local database of 2026-12-05) found the `zstd` this work added
for page compression under advisories on paths it does not call; it moved to 0.14.3, after which
clippy and the release tests passed again (1435, 0, 7). Three vulnerabilities remain that `main`
also has, in `libsqlite3-sys`, `cookie` and `url` (TODO-DEPS-001). `cargo deny` is not installed
here and did not run.

Not built: scoped replay certificates and history indexes (D58), a separate executor (D60), streamed
founding, region growth and further certificates (D61), input admission (D38), and the parts of the
query service in D59. Not run: a homogeneous-substrate workload. Nothing was pushed; CI has not seen
the branch.

After the close-out the maintainer approved the SQLite upgrade: `rusqlite` 0.41.1 and
`libsqlite3-sys` 0.39.1 (SQLite 3.54.1), whose `trace_v2` takes the connection mutably. Clippy and
the release tests passed (1435, 0, 7), and the durable nine-chunk world kept its timings, size and
roots ([comparison](../docs/performance/evidence/performance-redesign/sqlite-3.54/README.md)). Two
advisories remain (`cookie`, `url`). The maintainer also approved pushing the branch, so "nothing was
pushed" above describes the close-out, not what came after.
