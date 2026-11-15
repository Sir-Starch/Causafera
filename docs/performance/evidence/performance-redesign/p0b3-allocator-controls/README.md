# P0b3: allocator and timer controls

Nine fresh one-tick wet1 workers completed, with no timeouts/errors: three rotated repetitions
of System/timers-off, counted-System/timers-off, and counted-System/timers-on. Every child had a
six-second limit (54 seconds total child budget). Total observed parent wall time was about
15.16 seconds, including setup. No builds, tests or source edits overlapped the campaign.

All nine workers match exact typed water values, source anchors and all three digests. Each saves
and reopens its real bundle exactly with zero replay. The water/anchor/mana/thermal values also
match the independent P0b2b wet1 tick-one golden. Enabled exclusive timers sum exactly to the
`runtime.tick` inclusive root. All processes record CPU and RSS. Native allocation metrics are
explicitly **null**: they are unavailable, not measured zero. The counted control still records
allocation calls/bytes and live/peak requested heap.

## Measurements and limits

Median wall time in seconds (three raw samples per row; all samples retained):

| Mode | Tick | Save | Open | Sum of measured production stages |
| --- | ---: | ---: | ---: | ---: |
| System, timers off | 0.671063 | 0.181310 | 0.686823 | 1.610966 |
| Counted System, timers off | 0.654575 | 0.177938 | 0.706132 | 1.622624 |
| Counted System, timers on | 0.659242 | 0.188625 | 0.696591 | 1.622488 |

These short distributions do not establish an instrumentation overhead percentage. Native tick
samples range from 0.628127 to 0.689113 seconds; the ordering of small median differences cannot
justify a negative-cost or speedup claim. CPU frequency, filesystem cache and device wait remain
uncontrolled. The System control removes the allocator wrapper entirely, but both binaries retain
disabled diagnostic hooks; this does not measure those hooks against pre-instrumentation source.
It does not cover every workload/horizon, sampler overhead, or future parallel instrumentation.
The one-chunk control is not the nine-chunk baseline and does not close P0 attribution/statistics.

## Source, artifacts and reproduction

Base source is `b2173c7` plus the captured tracked patch and new native example in
`source-native.rs.gz`; every sample has the same source fingerprint
`9d1a5b9130dd27cc9661aa8fab2fb850ee8702b10cecd436f4ea780772fa0241`.
`binaries.json` pins the two release executables; original P0a binary identity remains historical
and is not overwritten. Diagnostic metadata report schema intentionally advances from 1 to 2:
allocator metadata is mode-specific, unavailable allocation fields may be null, and the headless
CLI accepts wet1. No simulation, observer, persistence or digest schema changes.

`raw-reports.tar.gz` retains all 73 original report/metadata/status/parent-output files, with
`raw-SHA256SUMS.json` verified against every archive member. Exact commands/order are recorded
in its `campaign.ndjson`; owned bundles remain under
`target/performance-redesign-p0b3-overhead-20261115/`. Do not label partial workers complete.

To verify in a new directory:

```bash
mkdir target/p0b3-recheck
tar -xzf docs/performance/evidence/performance-redesign/p0b3-allocator-controls/raw-reports.tar.gz -C target/p0b3-recheck
python docs/performance/evidence/performance-redesign/p0b3-allocator-controls/verify_overhead.py target/p0b3-recheck crates/causafera-runtime/tests/goldens/performance-continuation/wet1.ndjson.gz
```

The stdlib verifier checks the complete matrix, statuses, explicit null metrics, timer accounting,
source/recipe identity, exact per-tick projections, saved-head results and the independent golden.
It prints every stage sample and its median; [summary.json](summary.json) is the recorded output.

## Validation and files

Initial faithful failure: `cargo run --offline --release -p causafera-runtime --example simulation_cost_native -- --help`
exited 101 because the target did not exist. After implementation:

- `cargo test --offline -p causafera-runtime --example simulation_cost --example simulation_cost_native`:
  eight passing executions of the shared four-test harness (bounds, recipes, exit status, timeout/reap).
- `cargo clippy --offline -p causafera-runtime --all-targets --all-features -- -D warnings`: passed.
- `cargo build --offline --release -p causafera-runtime --example simulation_cost --example simulation_cost_native`: passed.
- `node tools/audit/check-entry-points.mjs`: 32 entries / 22 audit tests passed.
- Formatting, whitespace, all 73 archive hashes and the canonical verifier with P0b2b golden: passed.

| Files | Why |
| --- | --- |
| `crates/causafera-runtime/examples/simulation_cost_native.rs` | Explicit System allocator with no counting wrapper; share the actual production-path runner. |
| `examples/simulation_cost/allocator.rs` | Make availability explicit while preserving counted allocations. |
| `examples/simulation_cost/runner.rs` | Wet1 recipe, allocator identity, version-2 nullable report fields and shared direct recipe check. |
| Canonical plan; evidence root README/checksums; this directory | Decisions, true results, source/binary identities and reproducible evidence. |

Missing clone/copy/hash/SQL coverage and profiling closure remain P0 work. No full workspace/frontend
or audit-source-suite rerun is claimed; earlier audit environment failures remain unresolved.
