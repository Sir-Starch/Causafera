#!/usr/bin/env python3
"""The rest of the P11 matrix: twenty warmed windows of the large worlds, the
resources of each run, and opening a world that is not in the page cache.

    cargo build --release -p causafera-runtime --example v10_campaign
    python3 docs/performance/evidence/performance-redesign/p11-tails/run.py

Run from the repository root. Worlds are written under `target/`. Writes
`raw.ndjson` and `summary.json` beside this file, one process a case. A world is
dropped from the page cache with `posix_fadvise` after a `sync`, which needs no
privilege and leaves the metadata the filesystem itself holds in memory.
"""

import importlib.util
import json
import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
BINARY = Path("target/release/examples/v10_campaign")
WORLD = Path("target/p11-tails/world")

spec = importlib.util.spec_from_file_location("final", HERE.parent / "p11-final/run.py")
final = importlib.util.module_from_spec(spec)
spec.loader.exec_module(final)

# 20 measured windows after one of warm-up: (workload, workers)
TICKS = 21 * final.WINDOW
CASES = [
    ("w81", "1"),
    ("w256", "default"),
    ("w256", "1"),
    ("w1m", "default"),
    ("w1m", "1"),
]


def drop_from_cache(directory):
    os.sync()
    for path in directory.rglob("*"):
        if path.is_file():
            handle = os.open(path, os.O_RDONLY)
            try:
                os.posix_fadvise(handle, 0, 0, os.POSIX_FADV_DONTNEED)
            finally:
                os.close(handle)


def opened():
    out = subprocess.check_output([BINARY, WORLD, "open"], text=True)
    return json.loads(out)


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
    with (HERE / "raw.ndjson").open("w") as raw:
        for workload, workers in CASES:
            shutil.rmtree(WORLD.parent, ignore_errors=True)
            load = os.getloadavg()[0]
            out = subprocess.check_output(
                [BINARY, WORLD, workload, "group", str(TICKS), workers], text=True
            )
            lines = [json.loads(line) for line in out.splitlines()]
            times = [line["ms"] for line in lines[:-1]]
            summary = lines[-1]
            drop_from_cache(WORLD)
            uncached = opened()
            cached = opened()
            if uncached["continuation"] != summary["continuation"]:
                sys.exit("the reopened world holds another state")
            windows = [
                final.stats(times[start : start + final.WINDOW])
                for start in range(final.WINDOW, len(times), final.WINDOW)
            ]
            summary.update(
                case=f"{workload}/group/{TICKS}/{workers}",
                uncached_open_ms=uncached["open_ms"],
                cached_open_ms=cached["open_ms"],
                load_before=round(load, 2),
                load_after=round(os.getloadavg()[0], 2),
                warmed=final.stats(times[final.WINDOW :]),
                windows=windows,
            )
            samples.append(summary)
            raw.write(
                json.dumps({"workload": workload, "workers": workers, "ms": times}) + "\n"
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
            print(workload, workers, summary["warmed"], flush=True)
    shutil.rmtree(WORLD.parent, ignore_errors=True)


if __name__ == "__main__":
    main()
