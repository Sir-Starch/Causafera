# P0b2a: legacy hydrology numerical oracles

This green wave adds a downstream diagnostic entry point to the existing legacy executor.
`propose_observed` receives owned copies after each of the nine substages; normal `propose`
passes no observer and allocates no projections. No equation, substage order, RNG use, proposal,
receipt, digest, persistence schema or runtime commit behavior was changed. This does not implement
P2's numeric/audit separation and is not profiling-closure evidence.

## Explicit values and checks

The three goldens in `crates/causafera-domains/tests/goldens/hydrology-substages/` contain
explicit water volumes, forcing ET demand, edge storage/unspent inlet budgets, source/sink totals,
and pending export volumes after every substage. Cell keys are `(chart, chunk x, y, z, ordinal)`.
Only zero-storage, zero-demand cells are omitted, with the full lattice count checked separately;
all other cells and every edge are listed in canonical order. Coarse process rows include substage,
process, forcing identity, raw candidate, summed ceilings and accepted total, then every member's
weight, ceiling and grant. Entirely inert coarse groups are checked to contain only zeros and their
count is pinned. This format is a test oracle, not a new persistence protocol or authoritative label.

- `vertical.txt`: two forcing records, largest-remainder ties, a full receiver rejecting precipitation,
  infiltration, percolation and ET. Independent hand calculations check the accepted 6 + 3 source
  units, 8 infiltrated units, 7 percolated units and 19 ET units.
- `seam-conveyance-boundary.txt`: two chunks, heterogeneous conductance, seam conveyance competition,
  inlet exhaustion, groundwater routing, conveyance release and open-boundary exports.
- `coarse.txt`: a homogeneous non-singleton group of four cells, two forcing records and explicit
  group/member arithmetic for source, infiltration, percolation and ET passes.

All nine substage water budgets balance. The last projection is compared with every cell and edge
in the proposal. Normal and observed execution yield the same complete proposal, including receipts,
events and causal references; editing/discarding diagnostic copies leaves that proposal unchanged.
Forcing input reversal preserves the numerical projections. A transfer-limit rejection emits only
an uncommitted prefix, never the final conservation projection.

## Findings and capture provenance

Base HEAD was `c34ddbf`. Goldens were captured from the unchanged legacy arithmetic with only the
new diagnostic hook, using a temporary test that wrote projections under `target/p0b2a-capture/`.
The capture test was removed; the checked-in tests only read the pinned goldens and cannot update
them. Initial compilation failed because the diagnostic API did not exist. Fixture construction
caught a non-adjacent conveyance edge, corrected to the adjacent seam endpoints before capture.
A handwritten intermediate-budget check initially double-counted pending exports: current source
adds exports to the sink accumulator during routing and only postpones receipts until substage 8.
The stale internal comment was corrected to match that implementation; no ledger behavior changed.

A valid constructed heterogeneous four-cell coarse/two-forcing request is rejected by both legacy
entry points with `AcceptedExceedsRequested`. The direct negative oracle retains that measured
limitation and TODO-HYDRO-005 records the required contract-aware correction outside P0. It must
not become an accepted semantic rule for V10. The successful coarse golden uses a homogeneous
starting group, as required for the non-singleton baseline. An initial assertion that reversed
forcing inputs preserve raw proposal-vector ordering was stronger than the numeric contract;
the test instead checks numerical order independence while same-input diagnostic equivalence
still compares the entire proposal.

## Validation

All commands are offline:

- `cargo test --offline -p causafera-domains --all-features`: 202 tests passed, including the seven
  new oracle tests (zero doctests). After final projection assertions, the direct seven-test target
  was rerun and passed.
- `cargo test --offline -p causafera-runtime --test cost_profile_equivalence --test hydrology_legacy_compatibility`:
  eight passed. Profiling still preserves each wet tick, exact legacy snapshot bytes and future
  execution; existing stream/section/digest/resume goldens are unchanged.
- `cargo clippy --offline -p causafera-domains -p causafera-runtime --all-targets --all-features -- -D warnings`:
  passed, including a final rerun after the final test edit.
- `cargo fmt --all -- --check` and `git diff --check`: passed.

Compressed logs here retain the actual passing suite output. No performance campaign was rerun:
this wave captures numerical semantics only. Prior audit environment failures remain unresolved;
full workspace/frontend validation is not claimed.

## Changed files

| Files | Reason |
| --- | --- |
| `crates/causafera-domains/src/hydrology/evolution.rs` | Optional projection boundaries on the same executor; correct the export-ledger comment. |
| `crates/causafera-domains/src/hydrology/projection.rs`; `mod.rs` | Typed downstream projection values and public diagnostic exports. |
| `crates/causafera-domains/tests/hydrology_substage_oracles.rs`; its three golden files | Explicit nine-stage values, conservation, copy isolation, input order and rejection oracles. |
| `docs/development/todo-backlog.md` | Record the discovered coarse forcing rejection as TODO-HYDRO-005. |
| `plans/deterministic-simulation-performance-redesign.md` | Wave scope, decisions, actual results and checkpoint record. |
| Evidence root README/checksums; this directory | Discoverable evidence, log integrity and limitations. |

Populated runtime continuation goldens, remaining allocation/copy/hash/SQL attribution,
instrumentation-overhead measurements and attribution closure remain P0 requirements. P1 stays gated.
