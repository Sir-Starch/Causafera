# P11 campaign (2026-12-30)

Durable V10 sessions on the NVMe disk (btrfs), one fresh process per sample, cases interleaved.
`run.py` is the driver, `raw.ndjson` holds every tick of every sample, `summary.json` the per-sample
figures with the source commit. The sample itself is
`crates/causafera-runtime/examples/v10_campaign.rs`.

Machine: Ryzen 9 7950X3D (32 threads), 64 GB, Linux, release build. A desktop with other programs
running: one-minute load average 1.1 to 3.3 during the runs. No affinity was set.

This is a smaller campaign than the plan's protocol asks for: three samples of a case (five for W9)
rather than twenty windows, no confidence intervals, no device-write or SQL counters. WA, WH and WS
were not run here. A figure below is the median of the samples' figures unless it says otherwise.

## Gates

| Gate | Requirement | Measured | |
|---|---|---|---|
| W9, 100 ticks | <=3.0 s; tick p95 <=30 ms | 1.37 s; 16 ms (every tick durable: 1.54 s; 18 ms) | met |
| W9 save | p95 <=0.5 s | largest of 5: 87 ms | met |
| W9 open at saved head | p95 <=1.0 s, no older journal reads | largest of 5: 31 ms, no tick replayed | met |
| W9 archive | <=64 MiB at 100 ticks, <=128 MiB at 1,000 | 1.6 MiB; 9.5 MiB | met |
| W1M, 8 workers | tick p95 <=1.0 s over >=64 ticks | ticks 65 on: 914 ms (group), 918 ms (every tick) | met on a warmed world |
| W1M, 8 workers, from genesis | the same | ticks 1-64: 1,874 and 1,886 ms; ticks 6-57: 1,076 and 1,083 ms | **not met** |
| W1M, 1 worker | tick p95 <=4.0 s | 3.52 s from genesis, 2.08 s after | met |
| Parallel gain | 8-worker median <=0.5x 1-worker | 795 / 2,001 ms = 0.40 | met |
| Growth shape | per-cell time at 1 worker <=2x W81 | 1.56, 1.72, 1.87 us (W81, W256, W1M) = 1.2x | met, per cell only |
| W1M memory | peak <=4 GiB | 3.67 GiB after bootstrap (bootstrap itself 1.08 GiB) | met |

The steady per-cell memory clause is not part of this campaign and stays unmet (plan D45). History
age, observer overhead and the query gates were measured earlier and were not repeated. Growth shape
counts cells here, not faces.

## Other figures

| World | Cells | Median tick | Bootstrap | Save | Open | Archive after the run |
|---|---:|---:|---:|---:|---:|---:|
| W81 | 82,944 | 57 ms | 1.0 s | 77 ms | 292 ms | 19 MiB at 192 ticks |
| W256 | 262,144 | 183 ms | 3.1 s | 253 ms | 995 ms | 60 MiB at 192 ticks |
| W1M | 1,048,576 | 795 ms | 12.6 s | 969 ms | 4.4 s | 239 MiB at 192 ticks |

The first five ticks of a new W1M world take 1.7 to 2.0 s with 8 workers, and ticks settle from
about 950 to 790 ms near tick 58. Every 64th tick is a checkpoint and takes about 8.2 s on W1M,
because every changed page object is written and synced in turn; a p95 does not see it, a person
watching would.

Every sample of one workload and length reports the same continuation root and the same physical
root, whatever the durability mode and the number of workers.

Where the young world's time goes (profile of the first twelve ticks, one run, same build):

- ticks 2 to 5 rebuild the whole hydrology resolution plan (`hydrology.plan`, about 860 ms a tick
  against 5 ms otherwise), because the plan is cached for one set of chunk levels and the levels
  still move; the build is serial over every coarse cell;
- ticks 1, 5 and 9 also pay `continuation.collect_handles`, about 100 to 120 ms, which recurs
  through the run and lifts the p95 of ticks 6 to 57 above 1.0 s;
- lateral routing and anchoring cost more on the first tick (556 and 268 ms against 260 and 120).

Removing the plan rebuild alone would leave ticks 2 to 5 near 1.0 s, so passing from genesis needs
a plan built per chunk on the workers, a cheaper handle collection and some margin besides. Not
done.
