# SQLite 3.53.2 against 3.54.1

`rusqlite` 0.40.1 with `libsqlite3-sys` 0.38.1 against 0.41.1 with 0.39.1, which clears
RUSTSEC-2026-0459. `examples/v10_campaign.rs` built from the same sources but for that dependency,
nine wet chunks, 1,344 ticks, five runs of each side and durability, alternating; load average 1.0
to 1.5; Ryzen 9 7950X3D, local NVMe (btrfs). Medians of the runs, `summary.json` holds each.

| | Sync every tick | Group |
|---|---|---|
| Median tick | 12.44 to 12.46 ms | 10.70 to 10.67 ms |
| p95 tick | 14.67 to 14.79 ms | 12.93 to 12.87 ms |
| Run | 18.70 to 18.71 s | 16.28 to 16.31 s |
| Save | 14.2 to 14.2 ms | 14.3 to 14.2 ms |
| Open | 31.3 to 31.4 ms | 31.4 to 30.7 ms |

No difference stands out from the noise of five runs. The archive has the same size, and every run
reports the same continuation and physical roots. The legacy V9 catalog, which leans harder on
SQLite, was not timed.
