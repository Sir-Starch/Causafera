# TODO-PERF-004: the wet nine-chunk world before and after

The same world (`hydrology_benchmark_config(1, Area, true, true)`), 100 ticks, from one release
build of `98331f2` on a Ryzen 9 7950X3D, 64 GB, local NVMe (btrfs), load average 1.2 to 1.6.
"Before" is the legacy runtime and its V9 bundle, "after" the continuation runtime and its V10
history. `run.py` is the driver, `examples/v9_campaign.rs` and `examples/v10_campaign.rs` the
samples, `raw.ndjson` every tick and `summary.json` every sample. One V9 sample, three of each V10
durability; the V10 figures are medians. An uncached open drops the files from the page cache first.

| | V9 | V10, sync every tick | V10, group |
|---|---|---|---|
| Median tick | 4.49 s | 14.7 ms | 12.9 ms |
| p95 tick | 14.4 s | 17.2 ms | 16.1 ms |
| 100 ticks | 613 s | 1.54 s | 1.36 s |
| Save | 12.2 s | 87 ms | 86 ms |
| Open, uncached | 725 s | 43 ms | 43 ms |
| Open, cached | 700 s | 39 ms | 39 ms |
| Size on disk | 8.9 GB | 1.7 MB | 1.7 MB |
| Device writes | 21.6 GB | 11.4 MB | 4.3 MB |
| Processor time | 598 s | 1.3 s | 1.3 s |
| Peak resident | 1.44 GiB | 38 MiB | 38 MiB |

A V9 tick returns when it is on disk, so its durability is V10's "sync every tick". Each reopened
world holds the state that was saved.

The two are not the same work. A V9 bundle holds every causal and evidence record as the run made
it; a V10 history holds inputs, commits and checkpoints, and replays a tick to show its records. That
cost moved to the query: a first witness page of this world takes 0.3 to 0.9 s cold
([query mix](../p11-tails/README.md)). That both runtimes reach the same physical states is what the
differential tests hold them to, not this campaign.
