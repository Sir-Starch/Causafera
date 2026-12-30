# P11: startup age and inspection gates

Source: the tree at `f72f0f3` plus `crates/causafera-runtime/examples/open_age.rs`. Release build,
Ryzen 9 7950X3D, local NVMe, a desktop with other load. The world is the wet nine-chunk recipe (W9),
V10 durable, checkpoint interval 64, saved at 100, 1,000 and 10,000 ticks.

```text
open_age <empty directory> 20 100 1000 10000     # raw: age.ndjson
python3 cold.py                                  # over the kept worlds; raw: cold-cli.ndjson
```

| Ticks of history | 100 | 1,000 | 10,000 |
|---|---|---|---|
| Open, p95 of 20, ms | 32.5 | 33.5 | 33.3 |
| Pages read / page bytes | 60 / 4676900 | 60 / 4676999 | 60 / 4743164 |
| World directory, bytes | 2185556 | 14711066 | 102063240 |
| First witness page, 63 replayed ticks, in process, ms | 1212 | 1021 | 903 |
| Cached page of 100 witnesses, p95, ms | 0.02 | 0.02 | 0.02 |
| Longest stretch between cancellation checks, ms | 22 | 31 | 32 |

Against the plan's gates:

- **Startup against age** (p95 ratio at most 1.25 from 100 to 10,000 ticks): 1.02 here, and 1.12
  in an earlier run of the same program. **Met.** The page count does not grow; the page bytes grow by
  1.4%. The copies were opened with a warm operating-system file cache.
- **Cached historical page** (p95 at most 50 ms): **met.** It is served from the session's own cache.
- **Cold one-interval query** (p95 at most 3 s): **met.** In process, one sample per world, 903 to
  1212 ms. Through the command line, a fresh process each time (`cold-cli.ndjson`), p95 of the
  `history tick` and `history evidence` queries at 63 ticks past a checkpoint: 1.27 to 1.31 s.
- **Cancellation** (observed within 100 ms of a safe boundary): the longest stretch a cold query ran
  without asking was 32 ms. **Met** for replay; explanation queries have no job form (D48).
- `history ancestry` follows causes over several checkpoint intervals and took 3.9 to 6.4 s with its
  default budget of 64 ticks and 100 events, reporting itself incomplete. The gates above do not
  cover it.

## Cost of watching a live world

Source: `c82114d` plus `crates/causafera-runtime/examples/inspection_cost.rs`. The same W9 world,
300 durable ticks, group durability, nine samples of each mode taken in turn, one process a sample.
Raw lines: `overhead.ndjson`, driver: `overhead.py`.

| Mode | Median run, ms | Range, ms | Against plain |
|---|---|---|---|
| plain | 4343 | 4319 to 4352 | |
| observed: summary, world and one raster after every tick | 4364 | 4349 to 4378 | +0.5% |
| inspected: one other thread replaying the whole time | 4529 | 4498 to 4590 | +4.3% |

The final continuation root was the same in all 27 runs.

- **Normal observer** (at most 5% of median throughput): **met.** The observer here calls the read
  models in process; no server, encoding or client is in the measurement.
- **Heavy inspection** (at most 20%, roots unchanged): **met** for one replay worker. A replayed
  tick that collects witnesses takes about 550 ms here against about 14 ms live, so the worker was
  busy for the whole run and finished only about 8 ticks of it. Queue and memory bounds under many
  requests are not covered: there is no job queue (D48).
