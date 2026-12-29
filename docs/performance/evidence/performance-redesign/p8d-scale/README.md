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
