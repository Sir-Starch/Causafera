# Memory per cell (plan D55)

The W1M working-memory row asks for at most 1 KiB of steady continuation and numeric workspace per
hydrology cell, plus the measured state of the other domains, and a peak under 4 GiB. D45 recorded
the first as not met at 2,960 B per cell. One run of each measurement, release, Ryzen 9 7950X3D.

## Live heap

`heap_probe.rs` counts live bytes with its own global allocator, after every tick up to the 64th,
and names what holds the large allocations. Copy it to `crates/causafera-runtime/tests/` as
`zz_heap_probe.rs`, run it, and remove it:

```text
PROBE_SIDE=32 cargo test --release -p causafera-runtime --test zz_heap_probe -- --nocapture
PROBE_SIDE=32 PROBE_DRY=1 cargo test --release -p causafera-runtime --test zz_heap_probe -- --nocapture
```

Largest live heap after any of ticks 17 to 64, in bytes per cell (`heap_probe.txt`):

| Cells | Wet | Without water | Peak within a tick, wet |
| --- | --- | --- | --- |
| 262,144 | 1,007 | 28 | 2,719 |
| 1,048,576 | 1,002 | 23 | 2,413 |

## What it was made of

At 262,144 cells before the change, 2,878 B per cell: the handle table 1,792, the resolution plan
and the plan cache's copy of the ground 419, conveyance edges 125, everything else about 540.

- A handle is a 16-byte row in a bounded block; what one tick's events share is written once
  (`causal_address/rows.rs`). It was 56 bytes in one doubling vector.
- A collection runs when the table passes three times what was named, not four.
- A plan names each distinct constitutive key by a cell that has it and puts the key together when
  asked; the plan and its cache share the ground with the state instead of copying it.

## Time

`field_scale 32 32 <workers> 8 64` (`field_scale.txt`), against the P8d readings:

| Workers | Median, ms | p95, ms | Peak resident, GiB |
| --- | --- | --- | --- |
| 1 | 1962 (was 1953) | 2163 (was 2132) | 2.53 (was 3.42) |
| 8 | 835 (was 815) | 933 (was 955) | 2.70 (was 3.66) |

The continuation root after the 72 ticks is the one P8d recorded.

## After the ground stopped being copied (plan D57)

The measurements above were taken while each tick copied the ground into the next field, so the plan
cache's copy was a second one. With the ground shared between ticks the largest live heap after any of
ticks 17 to 64 is 919 B per cell at 262,144 cells and 914 B at 1,048,576 (peak within a tick 2,631
and 2,325 B), and `field_scale 32 32 8 8 64` reads median 831 ms, p95 933 ms, peak resident 2.51 GiB
with the same continuation root.
