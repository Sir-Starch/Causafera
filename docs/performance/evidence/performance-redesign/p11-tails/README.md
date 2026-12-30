# P11: the rest of the final campaign

What [p11-final](../p11-final/README.md) listed as not covered, except the homogeneous substrate.
Source `e3a28ad`, release build, Ryzen 9 7950X3D, 64 GB, local NVMe (btrfs), a desktop with little
other load (one-minute load average 1.0 to 3.5 before and after the runs).

- `run.py`: W81, W256 and W1M at 21 x 64 = 1,344 ticks, so 20 warmed windows each, with device
  writes, journal rows, pages and processor time, then an open with the files dropped from the page
  cache (`posix_fadvise`) and an open with them cached. One run of each case: `raw.ndjson`,
  `summary.json`.
- `examples/history_mix.rs`: the query mix on one wet nine-chunk (W9) history of 10,000 ticks
  (`history_mix.ndjson`), and how long taking a job takes (`acknowledge.ndjson`, run on the same
  history after the example gained that mode).

## Warmed tails

The first 64 ticks of each run are left out. p99 is the checkpoint tick: one tick in 64 is 1.6% of
them.

| Workload | Workers | Median | p95 | p99 | Max |
|---|---|---|---|---|---|
| W81 | 1 | 126 ms | 132 ms | 0.66 s | 0.77 s |
| W256 | 8 | 175 ms | 195 ms | 1.80 s | 2.06 s |
| W256 | 1 | 444 ms | 467 ms | 2.10 s | 2.36 s |
| W1M | 8 | 747 ms | 832 ms | 7.39 s | 8.41 s |
| W1M | 1 | 1924 ms | 2022 ms | 8.59 s | 9.60 s |

The W1M gates hold over the 20 windows: p95 832 ms against 1.0 s on 8 workers and 2.02 s against
4.0 s on one, the parallel median is 0.39 of one worker's (gate 0.5), and time per cell on one worker
grows 1.2x from W81 to W1M (gate 2x). A million-cell world stalls for about 7 to 9 s at every
checkpoint, which no gate reads.

## Writes, processor and open

Figures are of the whole run of 1,344 ticks.

| Case | Device writes, MiB | Pages | Processor, s | Peak, GiB | World, MiB | Save | Open uncached | Open cached |
|---|---|---|---|---|---|---|---|---|
| W81, 1 | 552 | 6,353 | 175 | 0.26 | 108 | 0.10 s | 0.38 s | 0.34 s |
| W256, 8 | 1,642 | 19,705 | 801 | 0.92 | 328 | 0.25 s | 1.24 s | 1.15 s |
| W256, 1 | 1,594 | 19,705 | 613 | 0.76 | 328 | 0.33 s | 1.29 s | 1.14 s |
| W1M, 8 | 6,523 | 78,407 | 3,469 | 2.88 | 1,293 | 0.98 s | 5.23 s | 4.80 s |
| W1M, 1 | 6,438 | 78,407 | 2,658 | 2.97 | 1,293 | 1.28 s | 5.24 s | 4.81 s |

One journal row is written per tick. Eight workers cost about 1.3 times the processor time of one.

## Historical queries, W9, 10,000 ticks

Cold is with no replayed tick kept, median of nine ticks; cached is one repeat with the default
256 MiB of kept ticks.

| Query | Cold median | Cold max | Cached |
|---|---|---|---|
| Witnesses of the head tick | 439 ms | 460 ms | 2 ms |
| One tick past a checkpoint | 303 ms | 305 ms | 2 ms |
| 63 ticks past a checkpoint | 904 ms | 912 ms | 2 ms |
| An early tick of the history | 397 ms | 667 ms | 3 ms |
| Ancestry over 10 ticks | 9.5 s | 9.5 s | 7 ms |
| Ancestry over 100 ticks | 67 s | 67 s | 83 s |
| Ancestry of a water balance | 1.8 s | 1.8 s | 14 ms |
| Ancestry of a heat balance | 9.5 s | 9.5 s | 7 ms |
| Refused transfers of a tick | 908 ms | 910 ms | 0.3 ms |
| Water explanation at the head | 1.06 s | 1.06 s | 0.7 ms |
| Descendants, 64 ticks a page | 20 s | 29 s | 20 s |

One interval of replay stays under the 3 s gate. A walk over more ticks than the cache holds gets
nothing from it: it evicts each tick before it could be asked again, and replays all of them
(TODO-PERF-005). No gate reads a walk of several intervals.

Taking a job from the session, which is what a ticking owner waits for, takes at most 0.45 ms (101
takes of a replay job, a water explanation and a thermal explanation), against the 50 ms gate.

## Still not covered

WH with a homogeneous substrate: the recipes derive substrate from terrain and cannot build one.
