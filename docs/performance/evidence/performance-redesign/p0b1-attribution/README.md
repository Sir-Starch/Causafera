# P0b1 DAG and evidence-validation attribution

This checkpoint refines measurement; it changes no equations, ordering, event identities or formats.
P0's remaining semantic-oracle and measurement-coverage requirements still block P1.

## Changes and verification

| File | Change |
| --- | --- |
| `crates/causafera-core/src/provenance.rs` | Split DAG commit into indexing, validation, ordering, resolution and installation; direct diagnostic test compares exact records and reconciles exclusive time. |
| `crates/causafera-runtime/src/history_reader.rs` | Time runtime evidence lookup, record validation and overlay append separately. |
| `crates/causafera-runtime/src/history_transaction.rs` | Time staged-evidence validation and frame preparation. |
| `crates/causafera-runtime/src/hydrology.rs` | Separate after-state cloning/anchor installation from evidence/DAG work. |
| `crates/causafera-persistence/src/history_store_reader.rs` | Time evidence COUNT lookups and per-frame index validation; count successful validation SELECT requests and result rows. |
| `crates/causafera-persistence/tests/history_store.rs` | Independently reconcile query requests/result rows on a real two-frame catalog and count evidence lookups. |
| `crates/causafera-runtime/tests/cost_profile_equivalence.rs` | Require the new diagnostic stages while preserving typed state and exact legacy bytes through forcing and a later tick. |
| Canonical plan, enclosing evidence index/checksum, this report and its four data files | Record scope, validation, source identities, raw samples and remaining gates. |

The new DAG test first failed with `missing DAG stage`, then passed after instrumentation. The
query-counter test initially expected a single validation pass, but measured two. Source inspection
confirmed `HistoryStore::durable_reader` calls `indexes_match_canonical`, followed by
`HistoryStoreReader::new_indexed` calling `validate_catalog_indexes` again. The test now checks both
observed passes explicitly: 24 SELECT requests, 22 returned rows and four frame validations for two
causal records and one evidence record. No validation was removed to make that test pass.

`sql.index_validation_query_requests` counts the SELECT APIs requested by **successful per-frame
index validation**: five per causal record, two per evidence record. Some zero-result streams are
lazy; this is not an engine-wide SQLite step counter. Result rows count actual decoded rows and
include one row for each COUNT result, not the count's numeric value. Catalog metadata queries,
failed validations, query planning internals and device reads are outside these counters.

Final checks passed:

- `cargo fmt --all -- --check` and focused Clippy with `-D warnings`.
- Core suite including doctest: 64 tests.
- Persistence suite: 126 tests, one existing manual latency probe ignored.
- Runtime history-reader tests: six; history-transaction tests: eight.
- Runtime exact profiling equivalence plus unchanged legacy compatibility: eight.

The audit-suite environmental failures recorded in P0a are still unresolved. The full workspace,
frontend and final performance-acceptance suites are not claimed here.

## Raw probes

`raw-reports.tar.gz` retains the exact reports, dirty tracked diffs, source-content fingerprints,
metadata, status files and test logs; `raw-SHA256SUMS.json` checks every member. `summary.json`
contains completed stage records, including allocator/process data and nested timing/counter maps.
The final executable digest is in `final-binary-sha256.txt`; it differs from the earlier P0a/matrix
instrumentation binary. The enclosing manifest retains the earlier binary digest as historical
measurement identity rather than replacing it with the new binary's hash.

| Probe | Result |
| --- | --- |
| Initial refined DAG/evidence timers, wet9 / three ticks | Completed in 41.549 s; exact saved-head reopen. |
| Final timers/counters, wet9 / three ticks | Timeout at 45 s during reopen; all three tick oracles retained. This is not a completed sample. |
| Final timers/counters, wet9 / one tick | Completed in 14.950 s; tick 6.293 s, save 2.012 s, open 6.458 s; exact saved-head reopen. |

Every complete tick-oracle record from all three probes matched the earlier clean-source matrix's
corresponding wet9 tick exactly. Exclusive span times reconciled with the tick root. These are
single diagnostic processes, not comparable speedups or statistically established overhead.
Instrumentation overhead and filesystem/background variability remain explicit limitations.

In the final one-tick probe, exclusive tick time included 4.025 s in evidence fetches and 0.607 s in
evidence COUNT lookups. Staged-evidence validation's remaining exclusive time was 0.150 s (2.39%
of the measured tick), and hydrology commit's remaining exclusive time was 0.092 s (1.46%).
The corresponding open requested **1,393,323** validation SELECTs, returned **2,170,845** result rows,
and decoded **360,979,049** frame bytes. The store's full-frame-scan counter was five; additional
reader validation traversals are separately visible in the timing records. These are representation/
validation costs of the actual measured workload, not estimates from a different benchmark.

A pure numerical solver cost, complete hash/copy/SQL totals, populated continuation/substage goldens,
and a reference performance campaign are not established by these probes. No P0 closure, V10
behavior or performance improvement is claimed.
