# P11: the final campaign

Source `20489de`, release build, Ryzen 9 7950X3D, 64 GB, local NVMe (btrfs), a desktop with little
other load (load average 1.1 to 3.4). 52 runs of `examples/v10_campaign.rs`, every one a fresh
process and a fresh durable V10 world, cases interleaved. `run.py` is the driver, `raw.ndjson` holds
every tick of every run, `summary.json` the per-run figures and bootstrap intervals.

"Warmed" leaves out the first 64 ticks of a run. The bootstrap intervals in `summary.json` are over
warmed ticks and resample whole processes; with 3 to 5 processes they are narrow and are no claim
about other machines or days. The roots of every run of one workload and length agree, in both
durability modes and for every worker count.

## Figures

Medians across processes; p95 is of warmed ticks unless said otherwise.

| Workload | Runs x ticks | Workers | Median tick | p95 tick | Save | Open | World, MiB | Peak, GiB |
|---|---|---|---|---|---|---|---|---|
| W0 | 3 x 1344 | 1 | 0.25 ms | 0.43 ms | 3 ms | 4 ms | 0.5 | 0.01 |
| W1 | 3 x 1344 | 1 | 1.07 ms | 1.38 ms | 4 ms | 6 ms | 1.6 | 0.02 |
| WA (8 actors) | 3 x 1344 | 1 | 1.17 ms | 1.59 ms | 4 ms | 6 ms | 1.3 | 0.02 |
| W9 | 3 x 1344 | 1 | 11.0 ms | 11.7 ms | 14 ms | 31 ms | 12.4 | 0.06 |
| W9, all fine | 3 x 1344 | 1 | 12.8 ms | 13.5 ms | 15 ms | 33 ms | 13.2 | 0.05 |
| WS9 (dry) | 3 x 1344 | 1 | 5.2 ms | 5.4 ms | 10 ms | 20 ms | 1.7 | 0.04 |
| WS81 (dry) | 3 x 1344 | 8 | 31.1 ms | 32.8 ms | 53 ms | 187 ms | 11.2 | 0.22 |
| W81 | 3 x 1344 | 8 | 55.7 ms | 61.9 ms | 78 ms | 294 ms | 107.7 | 0.40 |
| W81 | 3 x 192 | 1 | 129 ms | 135 ms | 97 ms | 288 ms | 19.4 | 0.35 |
| W256 | 3 x 192 | 8 | 181 ms | 199 ms | 250 ms | 976 ms | 60.1 | 1.16 |
| W256 | 3 x 192 | 1 | 453 ms | 471 ms | 319 ms | 968 ms | 60.1 | 1.05 |
| W1M | 3 x 192 | 8 | 791 ms | 866 ms | 969 ms | 4.4 s | 238.6 | 3.68 |
| W1M, sync every tick | 3 x 192 | 8 | 795 ms | 874 ms | 971 ms | 4.4 s | 238.6 | 3.64 |
| W1M | 3 x 128 | 1 | 1963 ms | 2027 ms | 1261 ms | 4.2 s | 178.0 | 3.71 |

W9 over its first 100 ticks, cold start included, five runs each:

| Durability | 100 ticks | p95 tick | Save | Open | World, MiB |
|---|---|---|---|---|---|
| group | 1.37 s | 15.8 ms | 86 ms | 30 ms | 1.6 |
| every tick | 1.54 s | 17.4 ms | 85 ms | 31 ms | 1.6 |

## Against the gates

| Gate | Requirement | Measured | |
|---|---|---|---|
| W9 100 ticks | 3.0 s; p95 30 ms | 1.37 s; 15.8 ms | met |
| W9 save / open | 0.5 s / 1.0 s | 86 ms / 30 ms | met |
| W9 world at 100 / 1,000 ticks | 64 / 128 MiB | 1.6 MiB / 12.4 MiB at 1,344 | met |
| W1M p95 tick, warmed | 1.0 s | 0.87 s | met |
| W1M single worker p95 | 4.0 s | 2.03 s | met |
| Parallel gain, W1M median | 0.5 of one worker | 0.40 | met |
| Growth, single-worker time per cell, W81 to W1M | 2x | 1.2x | met |
| W1M peak memory | 4 GiB | 3.71 GiB | met |
| W1M workspace per cell | 1 KiB | about 2.8 KB live at P8d; peak 3.7 KB | **not met** (D45) |

The first 64 ticks of a W1M world are slower: p95 1.29 to 1.30 s in the three runs, while the water
plan is rebuilt as resolution levels move. The protocol reads the gate after warm-up (D51).

Startup against age, inspection and observer gates:
[p11-inspection](../p11-inspection/README.md). W0 and WA against the P0 control:
[p8d-scale](../p8d-scale/README.md).

## Not covered

- WH with a homogeneous substrate: the recipes derive substrate from terrain and cannot build one.
  Only its fine against coarse comparison is here (`W9, all fine`).
- WL's historical query mix beyond [p11-inspection](../p11-inspection/README.md).
- Device writes, SQL row counts, all-thread CPU time per run and uncached opens were not recorded.
  Processor time and allocation of a tick are in [p8-resources](../p8-resources/README.md).
- W81 with one worker, W256 and W1M have one or two warmed windows a run, not twenty: read their
  tails as diagnostic.
