# P0 bounded baseline matrix, 2026-11-15

**Result: 27 completed samples, nine timeouts, zero worker errors. P0 remains incomplete.**
This is baseline measurement, not an optimized engine or an accepted V10 contract.
The maintainer explicitly authorized this matrix after the [P0a checkpoint](../README.md).

All 36 fresh subprocesses used the unchanged release binary and clean source
`8a00788962634c2849f222a2d1bdf0030a54d825`, source-content BLAKE3
`e01f6b323bee1757066ebedc7aa087f0a3f5b0d405e9552878e374dedb2cdc71`.
Cases, horizons and timer controls were rotated across the three repetitions. No builds, test
suites or source edits ran during measurement. Raw command vectors and metadata are retained.
Summed campaign subprocess/setup time was 859.087 seconds; each child's limit was 45 seconds.
The supervisor checks its kill deadline every 10 ms; parent-reported elapsed time also includes
metadata, dispatch and reaping. This is not a real-time scheduling guarantee.

## Observations

Medians below use only fully completed samples (three independent processes per populated row).
Tick seconds sum the requested public `tick()` calls, including normal summaries and persistence.
There are too few samples for tail-latency or confidence claims. Both timer modes retain the
counting allocator. Filesystem-cache state and CPU frequency are uncontrolled.

| Case | Ticks requested | Timers | Completed / timeout | Tick calls, s | Save, s | Saved-head open, s |
| --- | ---: | --- | --- | ---: | ---: | ---: |
| wet9 | 1 | on | 3 / 0 | 6.143697 | 2.108910 | 6.276986 |
| wet9 | 1 | off | 3 / 0 | 6.239011 | 2.110222 | 6.291248 |
| wet9 | 3 | on | 3 / 0 | 18.705528 | 2.072691 | 20.688233 |
| wet9 | 3 | off | 3 / 0 | 19.286219 | 2.122916 | 20.559557 |
| wet9 | 12 | on | 0 / 3 | — | — | — |
| wet9 | 12 | off | 0 / 3 | — | — | — |
| dry9 | 1 | on | 3 / 0 | 1.606229 | 0.216829 | 1.325740 |
| dry9 | 3 | on | 3 / 0 | 4.109789 | 0.510478 | 7.783408 |
| dry9 | 12 | on | 0 / 3 | — | — | — |
| vertical1 | 1 | on | 3 / 0 | 0.481701 | 0.149029 | 0.551828 |
| vertical1 | 3 | on | 3 / 0 | 1.604021 | 0.197017 | 2.090245 |
| vertical1 | 12 | on | 3 / 0 | 6.938274 | 0.040455 | 8.710695 |

Wet 12-tick workers retained six or seven complete tick-oracle records, then timed out during
another tick. Every dry 12-tick worker recorded all 12 ticks and timed out during saved-head open.
Completed stages in their raw reports are valid partial observations; these processes are not
included in the completed-run medians. No completion or save/reopen success is asserted for them.
No 100/1,000/10,000-tick run or larger topology was attempted.

## Correctness and evidence verification

`verify_matrix.py` checked the exact 36-case/repetition/mode coverage, statuses and completed
frontiers, constant source SHA/content hash, and the following:

- All **160** complete tick-oracle records agreed exactly for the same case and tick across
  horizons, repetitions and timer modes: typed water arrays, source anchors, physical/history/
  experiment digests and reported thermal/mana values. There are 31 distinct case/tick projections.
- Every recorded hydrology residual was zero. Wet/dry cases had 9,216 cells; vertical had 1,024.
  Every recorded dry-case bucket remained exactly zero.
- Every successful process recorded all requested ticks and exact saved/reopened snapshot equality,
  with zero recovery replay. Timeout processes retained their partial data and returned failure.
- For every instrumented completed tick, summed **exclusive** span times equalled the root's
  inclusive time, which did not exceed the surrounding production-call wall measurement.
  CPU metrics were present and reported live heap did not exceed process peak heap.
- All 290 raw files in `raw-samples.tar.gz` have independent SHA-256 entries in
  `raw-SHA256SUMS.json`. The archive preserves partial NDJSON and stderr bytes exactly.

P0a's focused Rust suites, unchanged legacy goldens and equivalence tests remain the code-validation
basis: no Rust source changed for this campaign. This matrix does not replace full substage or
populated continuation oracles, all-hash/clone/SQL attribution, allocator-wrapper overhead controls,
or the <=10% unexplained-time gate. Those are still mandatory P0 work before P1.

## Review and repeat

The archive contains reports/metadata only. Generated bundles remain under
`target/performance-redesign-p0-matrix-20261115/`; no saved original world was modified.
Every `matrix.ndjson` row includes its exact executable/arguments and original output directory.
A repeat must choose a new output directory, since the harness refuses overwriting an old campaign.
The release binary SHA-256 is recorded in the enclosing evidence manifest.

To validate a report copy independently, extract only into a newly created owned directory:

```sh
mkdir target/performance-redesign-matrix-review
tar -xzf docs/performance/evidence/performance-redesign/p0-matrix-20261115/raw-samples.tar.gz -C target/performance-redesign-matrix-review
python docs/performance/evidence/performance-redesign/p0-matrix-20261115/verify_matrix.py target/performance-redesign-matrix-review
```

Compare that output with `summary.json`. SHA-256 archive-member validation does not require
reopening or mutating any bundle. `matrix.ndjson`, `summary.json`, the verification script, raw
archive and member manifest are the full new evidence-file allowlist, together with this README
and the canonical plan/enclosing index/checksum updates. No runtime behavior changes in this wave.
