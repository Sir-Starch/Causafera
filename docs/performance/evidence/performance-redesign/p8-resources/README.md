# P8: processor, allocation and topology report

Source `75936a5` plus `crates/causafera-runtime/examples/tick_resources.rs`. Release build.
1,048,576 wet cells (32 by 32 chunks), V10 in memory without durability, 8 warm-up ticks, then 20
measured. One sample per row, on a desktop with other load (load average 2 to 7), so read small
differences as noise. Raw lines: `raw.ndjson`.

Machine: Ryzen 9 7950X3D, 16 cores and 32 threads, one NUMA node, two L3 caches: CPUs 0-7 and 16-23
share 96 MiB, CPUs 8-15 and 24-31 share 32 MiB. The runtime sets no affinity; the last two rows were
restricted from outside with `taskset`.

```text
tick_resources 32 <workers> 8 20
```

| Workers | CPUs | Wall, mean | Processor time a tick | Allocated a tick | Allocations a tick |
|---|---|---|---|---|---|
| 1 | all | 2038 ms | 2030 ms | 4654 MiB | 527,349 |
| 8 | all | 844 ms | 2889 ms | 5264 MiB | 537,671 |
| 16 | all | 761 ms | 3670 ms | 5264 MiB | 537,671 |
| 8 | 96 MiB L3 only | 787 ms | 2671 ms | 5264 MiB | 537,671 |
| 8 | 32 MiB L3 only | 842 ms | 2890 ms | 5264 MiB | 537,671 |

- 8 workers are 2.4 times as fast as 1 on the mean wall time, above P8's 2x, for 1.4 times the
  processor time. 16 workers are 2.7 times as fast for 1.8 times the processor time.
- A tick requests about 5 GiB from the allocator, some 5 KiB a cell. This was not broken down by
  stage here.
- Keeping 8 workers on the larger L3 was about 7% faster than leaving them unpinned in this sample.
  It is not adopted: one sample under load is not enough to choose an affinity policy, and it would
  hold only for processors shaped like this one.
- Fresh allocation is not where much of that time goes. With glibc told to keep what is freed
  (`MALLOC_MMAP_THRESHOLD_`, `MALLOC_TRIM_THRESHOLD_` and `MALLOC_TOP_PAD_` large), 12 ticks on
  8 workers averaged 818 ms against 844 ms, about 3%, one sample each.
- By stage, one later tick of 5106 MiB: lateral routing 2071 MiB, the rest of
  `hydrology.advance` 1268 MiB, conveyance 1016 MiB, `hydrology.execute` 316 MiB,
  `build_after_state` 200 MiB, anything else under 80 MiB each.
