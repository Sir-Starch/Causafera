# RFC-PERSIST-003: Continuation State and Reconstructable History

**Status:** Accepted (2026-12-28)
**Date:** 2026-12-28
**Depends on:** [RFC-TRACE-001](RFC-TRACE-001.md), [RFC-PERSIST-001](RFC-PERSIST-001.md),
[RFC-PERSIST-002](RFC-PERSIST-002.md), [ADR-007](../adr/ADR-007.md),
[performance redesign plan](../../plans/deterministic-simulation-performance-redesign.md)

## Summary

A new history generation, V10, stores what determines the future (continuation state, the execution
recipe, accepted inputs) and reconstructs causal witnesses by verified replay, instead of persisting
every event and receipt. This RFC defines what that state is, how events are identified, and how
states and commits are identified. V8 and V9 archives keep their bytes, identities and decoders.

Nothing in V9 execution reads anything defined here. What exists in source, and what is only
specified, is listed under [Implementation status](#implementation-status).

## Supersession scopes

In force since this RFC was accepted on 2026-12-28. Each concerns V10; V8 and V9 behaviour is
unchanged.

| Earlier contract | Replacement or addition |
| --- | --- |
| INV-014 "reconstructable from stored provenance" | Add: "Stored provenance may be a verified continuation checkpoint, the complete accepted inputs and the retained executor, from which each significant transition and its causal witnesses are determined exactly. Exact replay is stored provenance; narrative reconstruction is never evidence." |
| INV-019 | Add: "History that is reconstructable but not yet materialized is distinguished from materialized evidence, and reconstruction may be budgeted and asynchronous." |
| INV-026 "references to supporting causal traces" | Add: "A supporting reference may be a scoped stable event address with a verified materialized witness. A hash alone supports no numeric or causal claim." |
| RFC-TRACE-001 sequential identities and appended edges | Unchanged for V9. V10 uses event addresses and causal relations that do not depend on whether tracing is materialized. |
| RFC-PERSIST-002 every record canonical; all reachable bytes checked on open | Unchanged for V9. V10 journals inputs and commitments, pages continuation state, verifies what it consumes and offers a full scrub. |
| RFC-HYDRO-001 16-ary causal scaffolding and receipt retention | Equations, substage order, allocations, limiters and water accounting are unchanged. Aggregation nodes become cause sets; fine witnesses are produced by replay. |
| TODO-PERF-004 "every canonical record and digest unchanged" | Preserve physical and continuation behaviour and causal information; version representation, identifiers, history digest and evidence schemas. |

## Continuation state

Every field of the runtime, its hydrology state, pattern history, bootstrap state, systems and
scheduler has one class: Continuation, Recipe, Derived cache, Scratch, Derived evidence or
Telemetry. Accepted input is the seventh class of the plan and has no member yet, because no runtime
external input exists. The table is executable:
`crates/causafera-runtime/src/continuation_inventory.rs`. It fails on an unclassified field, on an
undeclared history read, if erasing evidence and telemetry changes the future, and if scratch holds
anything at a completed tick.

Domain types held by a field are one unit in that table. Their internal fields are covered by the
domain snapshot codecs, not classified individually.

V10's continuation root must include fields the V9 physical digest does not: `carrier_adapters`,
`pending_material_surface_changes`, `latest_physical_trace`, `latest_mana_trace`, `next_actor_id`
and hydrology's `active` region.

`continuation_inventory/tests/influence.rs` damages each Continuation field in a resumed run and
freezes what happens. Three results matter to later stages; none changes a classification:

- `latest_physical_trace` and `latest_mana_trace` change only the causes of later events. A
  comparison of state alone cannot see them, so the V9→V10 comparison must cover causes.
- Damaging `active_chunks`, `aggregate_actor_pool`, `bootstrap`,
  `executed_experiment_recipe_mana_sources`, `next_actor_id` or hydrology's `active` region moved
  nothing else within the probed ticks. They remain part of state identity. The hydrology solver
  reads the resident chunks and not the active set.
- `advanced_through` mirrors the scheduler clock and is overwritten by the next tick.

### History reads that select the future

Each needs the typed rule below before its history dependency is removed.

1. **Mana anchor** (`mana.rs`, `trace_descends_from`). After a mana batch, V9 sets
   `latest_mana_trace` to the smallest new trace that descends from the previous anchor, else the
   last new trace. Resolution reads it: without an anchor only terrain signals exist.
   *Rule:* continuation state holds an anchor epoch, and every continuation-held causal reference
   carries the epoch of the anchor it descends from. A committed event takes the current epoch if any
   parent is the anchor or carries the current epoch. Moving the anchor increments the epoch and
   marks only the new anchor. This equals the ancestry walk because nothing older than a new event
   descends from it. Every producer that moves the anchor, and every event kind, follows it.
2. **Experiment source receipt** (`experiment.rs`). V9 predicts the next trace identifier to embed it
   in the receipt fingerprint. *Rule:* the event address is computed before commit.
3. **Genesis** (`bootstrap.rs`). Each stage's effects are collected from the trace store and
   fingerprinted into the persisted stage result. *Rule:* genesis fingerprints the effects as it
   commits them; the bootstrap prefix is always fully audited.

### Where identity order affects behaviour

V9 orders these by `TraceId`, that is, by commit order. V10's canonical order must agree with V9 for
every pair that can meet in them:

- sensory acquisition sorts by `(sensor, source, channel, trace, position, magnitude)` and assigns
  acquisition identifiers in that order, so trace order reaches subjective identifiers;
- the mana anchor takes a minimum;
- `PhysicalPatternSample` orders by cause last;
- cause, origin and ancestry lists are kept sorted, which affects their encoding only.

Within one batch-committing producer, `operation_ordinal` therefore follows V9 proposal-key order. The
V9→V10 projection comparison (plan stage P2) is the test of this requirement.

### V9→V10 comparison projection

A comparison must cover every Continuation field. The only permitted differences are: evidence
storage, the representation of event references (including where a reference is folded into a
fingerprint), derived aggregation nodes, roots and format versions, and telemetry. No numeric field,
subjective state, schedule, forcing marker, rounding result, residence, face selection, random draw or
causal carrier may be excluded.

V9 rejects one heterogeneous coarse-forcing input with `AcceptedExceedsRequested`
([TODO-HYDRO-005](../development/todo-backlog.md)). V10 preserves that rejection. Changing it is a
numerical model revision with its own contract, not part of a representation change.

## Event addresses

`EventAddressV1` is 32 bytes, fields in this order, little-endian:

| Field | Type |
| --- | --- |
| `completed_tick` | u64 |
| `stable_producer_id` | u32 |
| `operation_schema_id` | u32 |
| `stable_subject_id` | u64 |
| `operation_ordinal` | u32 |
| `substage` | u16 |
| reserved, zero | u16 |

Genesis is tick 0; the first executed tick completes as tick 1. An address is unique within a
lineage. Byte order is not causal order.

**References.** A stored `CausalRef` is `1 ‖ address`, `2 ‖ legacy_trace_id: u64`, or
`3 ‖ lineage: [u8; 32] ‖ (1 or 2 form)`. Cross-lineage references do not nest. A branch shares its
parent's history up to and including the fork tick; a legacy trace predates every fork.

**Cause sets.** `count: u32`, then per range `tick: u64, producer: u32, operation: u32,
substage: u16, 0: u16, first_ordinal: u32, count: u32`. Ranges are sorted, disjoint and maximally
merged; any other encoding is rejected.

**Subjects.** Each domain namespace assigns counted identifiers: in canonical key order at bootstrap,
then from a persisted counter. A retired identifier is never reused. Encoding:
`namespace: u32, next: u64, count: u32`, then `id: u64, key_length: u16, key` in identifier order.
No identifier is a truncated hash.

**Canonical order** is `(tick, phase execution rank, producer rank, substage, microstage rank,
ordinal, subject)`. A parent in the same tick must precede its child and be present; a future or
duplicate address rejects the tick.

### Producers and operations

Producer identifiers 0–11 are the V9 scheduler registration identifiers, which also key the random
streams. Input admission is producer 12 (before Physics, no random stream, operation 45). Genesis is
`u32::MAX` and precedes admission. The table is `causafera_runtime::v10_ordering_table`.

- Actor action, population lifecycle and genesis commit one event at a time, and a later one may cause
  from any earlier one. All their operations share microstage rank 0 and order by ordinal.
- Thermal evolution ranks reservoir transfer, surface exchange, cell change, conservation.
- Hydrology's V9 event kinds are too coarse to order, so its operation identifiers are its V9
  process kinds. Within a substage: coarse process (rank 0); the events applying it (rank 1);
  conveyance inflow, baseflow and conveyance settlement, which read an applied settlement (rank 2).
  Lateral flow, boundary export and the separate evapotranspiration kinds are receipts, never events.
- Aggregation event kinds 41–43 are not V10 operations.

Recorded V9 edges are checked against these ranks. Experiment recipe sources appear in no same-tick
edge in the checked worlds; pattern sampling, thermal intake, perception and cognition emit no events.

## Random streams and execution order

A stream is ChaCha12 keyed by `world_seed: u64 ‖ time: u64 ‖ phase: u8 ‖ system_id: u64 ‖ 0×7`,
little-endian. `next_u64` takes two successive output words, low first. Float, integer-range and
shuffle sampling are the `rand` 0.8 algorithms, frozen by vectors computed independently of the code
(`crates/causafera-core/tests/rng_golden.rs`). No V9 production system draws from its stream today,
so no random counter is continuation state; a system that starts drawing must register that.

Seven phases execute as Physics, Mana, Resolution, Perception, Cognition, Action, Lifecycle. Their
discriminants (which seed streams) are not their execution ranks.

## Roots

Each preimage below is a sequence of fields, each preceded by its length as a little-endian u32,
hashed with BLAKE3. The first field is the domain string.

**Page key**, 26 bytes big-endian: `domain_schema: u32, chart: u64, stable_partition: u64,
page_kind: u16, page_ordinal: u32`.

**Page tree**: a radix-16 Merkle tree over key nibbles with single-branch paths compressed.

- empty: `("cf/page-tree/empty/v1")`, also the digest of an absent child;
- leaf: `("cf/page-tree/leaf/v1", key, page_digest)`, where the page digest covers decoded canonical
  bytes;
- node: `("cf/page-tree/node/v1", depth: u8, 16 child digests in nibble order)`, `depth` being the
  nibble index at which its keys first differ.

A root depends on the set of pages only. Incremental and cached computations must equal the
from-scratch definition.

```text
CommitRoot     = ("cf/commit/v10", previous, tick: u64, recipe, input_batch,
                  continuation_root, compact_audit, trace_registry)
ExperimentRoot = ("cf/experiment/v10", lineage_genesis, recipe, physical_root,
                  continuation_root, commit_root)
```

`PhysicalRoot` covers physical-value pages and `ContinuationRoot` all continuation pages with the
recipe reference and time. Compression, segment layout, fsync grouping, checkpoint interval, caches
and materialized evidence change neither. A matching root proves identity, not that an equation is
right.

## Commit, durability and recovery

A logical tick commits lineage, tick, recipe and predecessor root; the ordered accepted input batch
and deduplication frontier; continuation and physical roots; compact conservation and flow summaries;
change counts; and the evidence schema registry identity. It holds no per-cell transition,
fingerprint, receipt or cause row.

A submitted command is not durable. It is validated at the next tick's admission step, ordered by
`(requested_tick, producer_id, producer_sequence)`, and is `AcceptedDurable` only when the tick that
accepted it is durable. Replay uses recorded admission batches.

Objects are written and synced before one SQLite WAL/FULL transaction makes their roots visible;
partial ticks and orphans are never promoted. `GroupCommit` bounds unforced work to 32 ticks and
8 MiB and requests a flush at 250 ms, without promising that bound on a stalled device. A required
checkpoint (every 64 ticks by default) becomes durable in the same transaction as its tick, so the
durable tail never exceeds 63 ticks.

A queued tick is one fixed-size journal row: a checkpoint's page set is written and synced before the
tick is submitted. The 32-tick bound therefore keeps the queue far below 8 MiB, and no separate byte
limit is enforced.

Open reads the selected checkpoint and replays its tail, checking every tick's continuation root. It
does not read old evidence. Current-state verification, historical coverage and
`ArchiveAuditStatus` (`NotScrubbed`, `VerifiedThrough(root)`, corruption) are reported separately; a
full scrub is explicit and linear.

A historical query reports one of `Ready`, `ReconstructionRequired`, `Running`, `Partial`,
`Unknown`, `UnsupportedExecutor`, `Missing`, `IntegrityError`, `Cancelled`. Missing history is never
an empty result.

## Versions and compatibility

| Surface | V8 | V9 (current) | V10 (reserved) |
| --- | --- | --- | --- |
| Digest schema | 8 | 9 | 10 |
| History format major | — | 1 | 2 |
| Checkpoint format major | — | 1 | 2 |
| Runtime recipe section major | 7 | 7 | 8 |

Page and evidence schemas are versioned independently; unchanged binary sections keep their majors.
An unknown major or unknown required schema, executor or parameter is a typed failure, never a
fallback. A V9 archive is never rewritten in place or reinterpreted as V10. `upgrade-to-v10` verifies
it with its own reader and publishes a child lineage with a proof, referring to the immutable legacy
prefix.

## Implementation status

| Contract | State |
| --- | --- |
| Stream seed, sampling and phase order | Implemented; golden vectors |
| Addresses, references, cause sets, subjects, lineage, ordering | Types and goldens in `causafera-core`; no producer emits them |
| Producer and operation ranks | Declared; checked against recorded V9 edges |
| Page key, page tree, commit and experiment roots | Definitions and goldens in `causafera-persistence` |
| Field classes and history reads | Executable inventory |
| Typed replacements for the three history reads | Specified, not implemented (P2) |
| Per-field resume-influence tests for Continuation fields | Executable; every field has one |
| Page codec with its unsupported-major controls | Implemented in `causafera-persistence`; no writer uses it |
| Continuation page set | Sections with address dictionaries (plan D35), stored as objects and manifests; no catalog |
| Commit journal | SQLite chain of `CommitRoot` rows (format 2) in `causafera-persistence` |
| Durable session | `DurableSession`: every tick committed, checkpoint page sets, replay on open; no external inputs, no audit; `EveryTick` (default) or grouped transactions |
| Partitioned page layout | Hydrology only: immutable, value and origin pages, per chunk; other domains are section pages |
| Compression | A page object holds its payload as one zstd frame when that is smaller; digests and roots are of the payload |
| Physical root | `physical_roots`: one root per domain and one of them all, computed from the state when asked, not from value pages and not stored in the commit (plan D49) |
| Change tracking | Not written (P3) |
| Crash matrix | Process abort and I/O error at sixteen points; power loss not covered |
| Scrub | Chain from genesis and every checkpoint page; no external witness of the head |
| `GroupCommit` | `group_commit::GroupJournal`: one writer thread, one transaction per batch of at most 32 ticks |
| Input admission | Written with the first producer of external input (plan D38) |
| Command line | `create`, `open`, `resume`, `history`, `archive verify --full`, `upgrade-to-v10`, `upgrade-proof` |
| Upgrade from V9 | The history begins at the bundle's last tick; an inherited reference is an address of producer `0xFFFF_FFFE` with the V9 trace number as subject, not the tagged `CausalRef` form; the proof names the source by digest; no prefix manifest |
| Rectangle active region | Runtime recipe section major 8, written only for a rectangle; `Line` and `Area` recipes stay at 7 |
| Historical witnesses | By replay: one tick, one event, its parents, and its children in pages with stated coverage; tick ranges and typed evidence; verified ticks kept in a bounded in-memory cache; one tick's witnesses in pages; no job deduplication (P5) |
| Incremental page tree | Implemented and checked against the from-scratch definition; no runtime uses it |

## Non-goals

New physical models or approximations, a new database engine, deleting or converting existing
archives, and claiming any performance result. Budgets remain in the plan and are unmeasured for V10.
