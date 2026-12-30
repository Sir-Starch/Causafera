# Long-Run Experiments

Phase 24 provides the first executable deterministic Causafera simulation path. It is deliberately a small causal field experiment rather than a fabricated city or population.

## Executable loop

The bounded actor/material/mana path runs through the existing scheduler and commits:

```text
actor contact
→ chart-qualified material-surface transition and trace
→ canonical repeated physical samples
→ fixed-point mana proposal
→ per-cell Ground Truth commits
→ mana-mediated material-surface transition
→ range-limited physical signal
→ generic feature, subjective scene, and later action
```

Runtime failures are captured by the phase systems and returned from `Runtime::tick`. A canonical
256-bit state fingerprint covers simulation time, chart-qualified material-surface state and its
bounded transition history, mana state, resolution state, and the complete committed event/effect
ancestry.

## Laboratory workflow

`ExperimentRunner` executes bounded checkpointed runs. Strict replay executes the same plan twice and requires exact equality of deterministic results. The long-run suite compares:

- a control trajectory with continuous physical recurrence;
- an intervention trajectory with recurrence temporarily suppressed.

The suite requires the intervention to change the final canonical trajectory. This proves that the configured physical intervention has a causal effect; it does not prove emergence, intelligence, divinity, or a final attractor model.

## Commands

```text
cargo run -p causafera-cli -- doctor
cargo run -p causafera-cli -- run --seed 42 --ticks 1000
cargo run -p causafera-cli -- lab long-run --seed 42 --ticks 1000 \
  --checkpoint-interval 100 --suppression-from 400 --suppression-through 600
```

CLI names and rendered summaries are non-authoritative developer metadata. Wall-clock measurements are excluded from canonical replay results.

### Saving and resuming a run

```text
cargo run -p causafera-cli -- save --seed 42 --ticks 1000 --path run.v10
cargo run -p causafera-cli -- open --path run.v10
cargo run -p causafera-cli -- resume --path run.v10 --ticks 1000
cargo run -p causafera-cli -- run --seed 42 --ticks 1000 --history run.v10 --durability every-tick
cargo run -p causafera-cli -- history tick --path run.v10 --tick 500
cargo run -p causafera-cli -- history event --path run.v10 --event <address>
cargo run -p causafera-cli -- history parents --path run.v10 --event <address>
cargo run -p causafera-cli -- history ancestry --path run.v10 --event <address> --limit 1000
cargo run -p causafera-cli -- history children --path run.v10 --event <address> --max-ticks 64
cargo run -p causafera-cli -- history evidence --path run.v10 --tick 500
cargo run -p causafera-cli -- archive verify --full --path run.v10
```

A saved run is a **V10 history**: a directory with a commit journal (`journal.sqlite`) and the pages
of its checkpoints. It does not keep why anything happened; the reasons are recomputed by replay when
asked. `save`, `run --history` and `create --history-format v10` make one and refuse a directory that
holds anything. `resume --ticks 100` run twice is 200 ticks of progress. Without `--history`, `run`
keeps nothing.

Durability is `group` by default (ticks are committed in groups of at most 32, so a crash can lose
the last group) or `every-tick`. A lost tick leaves no trace in the journal: `resume` goes on from the
last committed one and simulates the rest again identically, without saying how many there were.

`run` and `save` print two identities. `continuation` covers everything that decides what happens
next, event references included. `physical` covers only where matter, water, heat, mana and bodies
are, so a V9 and a V10 session of one world, or two histories that reached the same values, agree on
it; `physical_roots` in the library gives one root per domain, which says where two worlds differ.
Running counts such as `physical_events` are not part of a saved state, so they cover one unbroken
run. The explanation library (`DurableSession::hydrology_explanation` and its thermal,
bootstrap-record and material-surface-loop siblings) explains the state after the last tick in the
claims V9 makes; no command prints them. `DurableSession::explanation_job` takes the same question
as a job that owns what it reads: it answers for the head it was taken at, on any thread, while the
session goes on ticking. The desktop analysis runs that way.

### V9 bundles

`--history-format v9` makes `run` and `save` use the legacy runtime, for comparison with older runs.
`resume` recognizes which kind of history a path holds.

```text
cargo run -p causafera-cli -- save --history-format v9 --seed 42 --ticks 1000 --path run.bundle
cargo run -p causafera-cli -- resume --path run.bundle --ticks 1000
```

A bundle keeps the whole causal and evidence history (`catalog.sqlite`, `segments/`), a checkpoint
of the bounded state, and a portable snapshot of it (`checkpoints/`, `snapshots/`). `resume`
restores the latest checkpoint, re-executes and checks every durable tick after it, and appends to
the same bundle. It prints `lost_ticks` and `lost_generations` for the ticks a crash had flushed but
not published; they are reported, never promoted, and simulated again identically. A legacy
single-file snapshot cannot be resumed in place. Convert an accepted schema-8 file with
`cargo run -p causafera-cli -- resume --path legacy.otps --migrate-to run.bundle --ticks 0`.
Migration validates the source, copies its complete causal graph and available legacy receipts, and
publishes a new bundle with a catalog-bound proof of the source and destination identities. The
source remains unchanged; rerunning the same conversion opens the existing bundle without
duplicating records. The proof names gaps in typed legacy evidence, so a complete causal graph does
not imply complete historical Explanation.

### Histories and upgrades

`create` refuses a directory that is not empty. `create` and `resume` save the head, so the next
`open` replays nothing; `--durability` and the 32-tick bound of `group` mean the same as for
bundles. `history tick` prints event addresses
(`tick.producer.operation.subject.ordinal.substage`) that the other queries take, and `next` is the
place to continue from with `--after`. An address at
tick 0 belongs to the genesis state, which has no events to show. `parents` stops at the direct
causes; `ancestry` follows theirs too, newest first, and reports `complete=false` when `--limit` or
`--max-ticks` ran out before the chain did. `children` reports
`searched_through` and `complete`: with `complete=false`, later ticks may hold further effects, and
raising `--max-ticks` or `--limit` searches further. Every command opens the directory as its only
writer, so it is refused while another process is using it.

A V9 bundle can be carried on as a new V10 history:

```bash
cargo run -p causafera-cli -- upgrade-to-v10 --source run.bundle --path run.v10
cargo run -p causafera-cli -- upgrade-proof --path run.v10
```

The bundle is copied and only the copy is opened, so it needs as much free space as the bundle
takes, and nothing may write it meanwhile. The history begins at the bundle's last tick. Events from
before it are answered as `status=legacy` with their V9 trace number: why they happened is in the
bundle, not in the history. A bundle that lost ticks in a crash must be resumed first.

## Bounded material-surface diagnostic

The production `Runtime::new` benchmark harness was run twice in release mode with one promoted
actor, one sensor, bootstrap population eight, one chart-qualified material site, a four-tick
warm-up, and 32 measured scheduler ticks. Both runs produced 34 actor contacts and one
mana-to-material transition. Each produced a 160,989-byte snapshot, provenance growth of 734,
and a 15,834-byte bounded `world_chunks` response.

Observer-off ticks took 2,828,303 ns and 2,475,761 ns; equivalent bounded-query ticks took
2,398,500 ns and 2,707,732 ns. The resulting signed deltas were -429,803 ns and 231,971 ns.
Those short local observations deliberately do not estimate query overhead, throughput, memory
usage, or scale. The benchmark demonstrates only that the bounded production path exercised the
material loop and observer projection under its stated envelope.

## Bounds and deferred scope

Runs, checkpoints, field dimensions, pattern batches, resolution signals, and research observations are capped. Provenance grows with accepted state transitions, so substantially larger workloads require TODO-PERF-001 benchmarks and later persistence/compaction work.

`plans/performance-baseline-and-digest-cost.md` (completed) measured the concrete mechanism behind this
caveat. `RuntimeState::snapshot`, called on every tick and every observer poll, recomputed two digests
from scratch every time rather than incrementally: `history_digest` re-scanned the *entire* causal
trace store from tick 0, and `physical_state_digest` re-scanned, among other state, the unpruned
`thermal_receipts`/`thermal_conservation_receipts` maps, which gain one new entry every tick with no
eviction anywhere in the runtime. At a fixed, unchanging small workload this made mean per-tick wall
time grow 6.8x over 512 ticks, driven mainly by trace-store accumulation (`history_digest` alone rose
from 9.7 ms to 125.7 ms across that span) with a smaller contribution from `physical_state_digest`'s
own unbounded thermal-receipt growth (4.8 ms to 7.7 ms) — a long-run experiment's cost was not
constant per tick, it grew with the run's own length, and by more than one mechanism. One of those two
mechanisms is now fixed and the other is not.

`history_digest`'s trace-event scan is now incremental, with no schema change: that input is written
first in the digest sequence, with nothing but cheap bounded content after it, so a running
accumulator is resumed and a small bounded tail appended on each call. The digest's value is
unchanged, asserted against a retained full-rescan reference across ticks, repeated observer polls,
and snapshot export/import/resume. Measured at the same fixed workloads: 64 ticks that cost 147 ms
after seven warm-up batches now cost 22 ms, and the run-length penalty those batches represent falls
from 6.7x to 1.7x — what remains of it is the second mechanism below, not this one.
`physical_state_digest`'s thermal-receipt growth is measured and real but is **not** fixed by that
plan, and remains present: the unbounded maps sit in the *middle* of its write sequence, with further
arbitrarily-mutable current-tick state written after them, so the same technique does not apply
without reordering the write sequence — which would itself change the digest's output and require a
deliberate schema
migration this plan does not attempt. It is recorded as an open follow-up (retention/compaction of
thermal receipts, a reordered-and-versioned digest, or a composable digest primitive) rather than
closed by that plan.

This bounded path includes a causally bootstrapped promoted actor, physical perception, subjective
scene construction, and later action. It does not establish a broad resident population model,
language, economy, city growth, historical synthesis adapters, or social emergence. Those domain
libraries remain available foundations, but inventing placeholder populations would violate the
roadmap constraints.
