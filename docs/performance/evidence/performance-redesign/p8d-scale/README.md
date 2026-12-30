# P8d: million-cell, growth-shape and history-age readings (2026-12-29)

One machine (Ryzen 9 7950X3D, local NVMe), release build of commit `ff106dd` with the
`hydrology.edges` counter and the activity output of `field_scale` added on top. One run each, so
these are readings, not the protocol's repeated campaign: no confidence intervals.

## Reproduction

From the repository root:

```bash
cargo build --release -p causafera-runtime --example field_scale
cargo build --release -p causafera-cli
target/release/examples/field_scale <width> <height> <workers> 8 64   # field_scale.txt
for n in 100 10000; do
  target/release/causafera create --history-format v10 --path <dir>/h$n --ticks $n
  target/release/causafera open --path <dir>/h$n
done
python3 docs/performance/evidence/performance-redesign/p8d-scale/open_age.py <dir>   # open_age.txt
```

## Growth shape, one worker

Median tick time over hydrology cells plus conveyance edges.

| Chunks | Cells + edges | Median, ms | ns per cell or edge | Against 81 chunks |
| --- | --- | --- | --- | --- |
| 81 | 155,163 | 122 | 786 | 1.00 |
| 256 | 490,476 | 443 | 903 | 1.15 |
| 1024 | 1,962,021 | 1953 | 995 | 1.27 |

Budget: at most 2x.

## History age

The default recipe, whose world is small, opened 100 times each, alternating. After 100 and after
10,000 ticks an open reads the same 13 pages and 62,346 bytes and replays nothing; p95 5.72 ms and
5.73 ms, ratio 1.00 against a budget of 1.25. A large world's history was not aged.

## Watching a session

`v10_observer_overhead <empty directory> 9` on the nine-chunk conductive wet recipe (W9), built from
the commit that adds that example: 100 ticks of a durable V10 session, unwatched against one runtime
summary queried and encoded after every tick. `observer_overhead.txt`; budget 5%, roots equal.

```bash
cargo run --release -p causafera-runtime --example v10_observer_overhead -- <empty directory> 9
```

## W0 and WA against the P0 control

The control is `e0a35b9`, the tree before this redesign, with `examples/control_cost.rs` copied in
and its V10 branch removed; extract it with `git archive` and build it into its own target
directory. `control_cost.py` runs control, the V9 path and V10 in separate processes, nine
alternating rounds; `control_cost.txt`. Budget: no more than 10% slower than the control. The V9
path is 3.0% (W0) and 1.3% (WA) slower; V10 takes 2% and 4% of the control's time.

## Live heap per cell

Superseded: the budget is met since plan D55, see [`../d55-memory/README.md`](../d55-memory/README.md).

`heap_probe.rs` counts live bytes with its own global allocator on 16x16 wet chunks and names what
holds the allocations of 1 MiB and more. Copy it to `crates/causafera-runtime/tests/`, run it as
below and remove it; `heap_probe.txt`. Budget: 1 KiB per cell, not met.

```bash
CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
  cargo test --release -p causafera-runtime --test heap_probe -- --nocapture
```
