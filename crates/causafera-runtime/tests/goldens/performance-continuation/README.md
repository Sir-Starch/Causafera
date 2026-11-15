# P0 legacy continuation fixtures

`wet1` is `hydrology_benchmark_config(0, Line, true, true)`, seed 20260731.
`populated-wet1` uses that same production recipe with two actors, one sensor per actor,
bootstrap population 16, mana effect threshold 1 and hysteresis 0. Neither recipe uses fixture
constructors for production state. Every world is initialized by `Runtime::new`.

Each `*-01.snap.gz` through `*-12.snap.gz` is an exact bounded revision-2/schema-9 envelope
exported at that tick. All persisted continuation sections are present. The causal/evidence
history lives outside the envelope and is named by its history anchor: these files cannot resume
by themselves. Tests reconstruct the matching legacy history through the real tick path.
The bounded hot trace cache is derived from history and is not embedded or asserted as continuation.
This captures the existing persisted contract; the performance plan's P1 exhaustive runtime-field
inventory remains separate work.

`*.ndjson.gz` has twelve explicit numerical projections, with source anchors in a separate object.
Values include every water bucket, edge storage, mana/thermal cells, reservoir budgets, material
condition/contact/heat/gate state, actor position/energy, aggregate population and selected counters.
The full envelope sections additionally pin pending samples, future counters, actor perception,
subjective continuity/attention/body/self models, forcing/resolution state, retained receipts,
bootstrap and the other persisted fields. Existing typed decoders compare those complete sections,
rather than accepting a digest match as numerical proof.

`SHA256SUMS.json` lists all 26 compressed artifacts, their compressed/decoded lengths and SHA-256.
The golden tests read these files only; there is no update switch. Capture provenance, actual
commands and the save/open/future check are recorded in
[canonical evidence](../../../../../docs/performance/evidence/performance-redesign/p0b2b-continuation-oracles/README.md).
These are one-chunk correctness oracles, not nine-chunk performance results or scale evidence.
