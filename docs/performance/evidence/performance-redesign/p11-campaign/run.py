#!/usr/bin/env python3
"""The P11 campaign: every case in fresh processes, cases interleaved.

    cargo build --release -p causafera-runtime --example v10_campaign
    python3 docs/performance/evidence/performance-redesign/p11-campaign/run.py

Run from the repository root on a quiet machine. Worlds are written under
`target/`, which must be on the disk whose cost is meant to be counted. Writes
`raw.ndjson` (every tick of every sample) and `summary.json` beside this file.
"""

import json
import os
import platform
import shutil
import statistics
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
BINARY = Path("target/release/examples/v10_campaign")
WORLDS = Path("target/p11-campaign")
WINDOW = 64

# (workload, durability, ticks, workers, samples)
CASES = [
    ("w0", "group", 100, "default", 3),
    ("w1", "group", 100, "default", 3),
    ("w9", "group", 100, "default", 5),
    ("w9", "every", 100, "default", 3),
    ("w9", "group", 1000, "default", 3),
    ("w81", "group", 192, "default", 3),
    ("w81", "group", 192, "1", 3),
    ("w256", "group", 192, "default", 3),
    ("w256", "group", 192, "1", 3),
    ("w1m", "group", 192, "default", 3),
    ("w1m", "every", 192, "default", 3),
    ("w1m", "group", 128, "1", 3),
]


def rank(sorted_values, percent):
    return sorted_values[max(0, -(-len(sorted_values) * percent // 100) - 1)]


def stats(values):
    ordered = sorted(values)
    return {
        "ticks": len(ordered),
        "median_ms": rank(ordered, 50),
        "mean_ms": round(statistics.fmean(ordered), 3),
        "p95_ms": rank(ordered, 95),
        "p99_ms": rank(ordered, 99),
        "max_ms": ordered[-1],
    }


def main():
    if not BINARY.exists():
        sys.exit("build the example first")
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    dirty = subprocess.check_output(
        ["git", "status", "--porcelain", "--", "crates"], text=True
    ).strip()
    if dirty:
        sys.exit("the sources differ from the commit:\n" + dirty)

    samples = []
    raw = (HERE / "raw.ndjson").open("w")
    for sample in range(max(case[4] for case in CASES)):
        for workload, durability, ticks, workers, count in CASES:
            if sample >= count:
                continue
            world = WORLDS / "world"
            shutil.rmtree(world, ignore_errors=True)
            load = os.getloadavg()[0]
            out = subprocess.check_output(
                [BINARY, world, workload, durability, str(ticks), workers], text=True
            )
            lines = [json.loads(line) for line in out.splitlines()]
            times = [line["ms"] for line in lines[:-1]]
            summary = lines[-1]
            summary.update(
                durability=durability,
                asked_workers=workers,
                sample=sample,
                load_before=round(load, 2),
                load_after=round(os.getloadavg()[0], 2),
                all=stats(times),
                windows=[
                    stats(times[start : start + WINDOW])
                    for start in range(0, len(times), WINDOW)
                    if len(times[start : start + WINDOW]) == WINDOW
                ],
            )
            samples.append(summary)
            raw.write(
                json.dumps(
                    {
                        "workload": workload,
                        "durability": durability,
                        "ticks": ticks,
                        "workers": workers,
                        "sample": sample,
                        "ms": times,
                    }
                )
                + "\n"
            )
            raw.flush()
            (HERE / "summary.json").write_text(
                json.dumps(
                    {
                        "commit": commit,
                        "machine": platform.processor() or platform.machine(),
                        "logical_cpus": os.cpu_count(),
                        "kernel": platform.release(),
                        "samples": samples,
                    },
                    indent=1,
                )
                + "\n"
            )
            print(workload, durability, ticks, workers, sample, summary["all"], flush=True)
    shutil.rmtree(WORLDS, ignore_errors=True)


if __name__ == "__main__":
    main()
