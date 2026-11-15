# P0b2b: wet and populated continuation goldens

The two one-chunk production recipes completed twelve ticks each. At every tick the test matches
an explicit numerical/source-anchor projection and decodes every persisted continuation section
from a pinned bounded envelope into its existing typed snapshot structure. It also compares the
entire encoded envelope, including header and history anchor. This checks values and continuation
fields directly, not digest distance or observer summaries alone.

## Recipes and activity

Both use the canonical hydrology benchmark seed 20260731, radius zero, Line, conductive water,
tick-three forcing and the existing production bootstrap. `wet1` leaves actors/population absent.
`populated-wet1` requests two actors, one sensor per actor and initial population 16, with mana
material-effect threshold 1 and hysteresis 0. At tick twelve it has 18 committed contacts/actions,
70 perceived features, one mana physical effect, two actors and aggregate population 14 (the two
promoted actors account for the remainder). Material condition is 20 versus 18 contacts; this is
an actual mana consequence. Nonempty subjective scenes and evolving thermal energy are asserted.
Hydrology and thermal retained conservation receipts have exactly zero residuals.

[summary.json](summary.json) reports explicit final values and all recorded horizons. Both cases
have 1024 water cells at each of twelve ticks. There is no populated-scale claim.

The new durable scenario saves the populated wet world at tick six, drops it, reopens its real
bundle with zero replay/lost ticks, and compares its full summary and every persisted typed section
with an uninterrupted production runtime through tick thirteen. The generated bundle is retained
under `target/p0b2b-resume/` at the path printed in `resume.log.gz`.

## Golden scope and provenance

The [fixture directory](../../../../../crates/causafera-runtime/tests/goldens/performance-continuation/README.md)
contains 24 bounded envelopes and two NDJSON projections (15,094,678 compressed bytes total).
Its checksum manifest names every file, with compressed/decoded lengths and SHA-256. The largest
snapshot is about 8.2 MB decoded. A bounded envelope references its matching external history;
these are not self-contained legacy snapshots. Full persisted sections include future counters,
pending samples, hydro forcing/registry/node IDs, resolution policy, pattern history, actor objective
and subjective state, material gates/thermal state, bootstrap and retained receipts. The derived
hot trace cache is not stored. P1 still owes the exhaustive inventory of all runtime fields and
execution-time history reads; these goldens do not claim to settle that inventory.

Capture ran on base `4c59a05` with the dirty source recorded by `capture-metadata.json`,
`capture-tracked.diff.gz` and `capture-test-source.rs.gz`. A temporary capture adapter wrote only
to fresh `target/p0b2b-capture/` case directories; it was then removed. Final tests cannot regenerate
or replace expected fixtures. The shared solver, runtime, persistence codecs and numerical equations
were not edited in this wave. `flate2` 1.1.9 was already locked and was added only as a test dependency
so tests can read compact fixtures without spawning an external decompressor.

The first test compile caught a wrong forcing-field name. Initial golden checks failed because
fixtures did not exist, and one copy attempt found the missing parent directory. The directory was
created before the final passing checks; the missing-fixture failure log is retained. An early
partial-name `--exact` invocation ran zero tests and is not counted as validation. Both initial
capture tests subsequently passed all twelve ticks and their non-vacuity assertions. No failed or
partial capture is labeled complete.

## Validation

Each new scenario ran separately under `timeout 45s`, using
`cargo test --offline --release -p causafera-runtime --test performance_semantic_oracles NAME -- --exact --nocapture`:

- `wet_twelve_tick_continuation_matches_typed_legacy_goldens`: passed, 8.66 s test body.
- `populated_contact_mana_thermal_continuation_matches_typed_legacy_goldens`: passed, 8.76 s.
- `populated_wet_bundle_preserves_its_uninterrupted_future`: passed, 23.56 s; save 6 / continue 13 / replay 0.

The existing negative control
`cargo test --offline --release -p causafera-runtime --test material_surface_loop material_surface_loop_without_mana_has_no_material_consequence -- --exact`
passed under the same 45-second command cap: only enabled mana yields the material consequence.
`cargo clippy --offline -p causafera-runtime --all-targets --all-features -- -D warnings`,
`cargo fmt --all -- --check`, `cargo metadata --offline --format-version 1 --no-deps` and
`git diff --check` passed. Compressed logs retain all actual outcomes, including the initial
missing-fixture failure. Capture/check durations include oracle work and are not benchmark results.
No performance matrix, full workspace/frontend suite or audit-environment repair ran in this wave.

## File inventory

| Files | Reason |
| --- | --- |
| `crates/causafera-runtime/tests/performance_semantic_oracles.rs` | Two per-tick typed goldens and one real save/open/future scenario, with activity checks. |
| `crates/causafera-runtime/tests/goldens/performance-continuation/` (26 artifacts, README, SHA256SUMS.json) | Pin all twelve horizons for both recipes; the manifest individually names every artifact. |
| `crates/causafera-runtime/Cargo.toml`; `Cargo.lock` | Already-locked `flate2` test dependency, with no production dependency change. |
| Canonical ExecPlan | Scope, decisions, actual evidence and checkpoint record. |
| Evidence root README/checksums; this directory | Capture provenance, raw logs, typed summary, limitations and artifact integrity. |

P0 measurement coverage, allocator/timer overhead and attribution closure remain unfinished.
P1–P11 remain gated and the overall redesign is incomplete.
