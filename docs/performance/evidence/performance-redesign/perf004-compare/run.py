#!/usr/bin/env python3
"""The before/after comparison `TODO-PERF-004` asks for: the nine-chunk wet world,
100 ticks, as a V9 bundle and as a V10 history, from one build on one machine.

Build first: cargo build --release -p causafera-runtime \
    --example v9_campaign --example v10_campaign
"""

import json
import os
import shutil
import statistics
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[4]
EXAMPLES = ROOT / "target/release/examples"
WORLD = ROOT / "target/perf004-compare/world"
TICKS = 100
CASES = [("v9", 1), ("v10-every", 3), ("v10-group", 3)]


def drop_from_cache(directory):
    os.sync()
    for path in directory.rglob("*"):
        if path.is_file():
            handle = os.open(path, os.O_RDONLY)
            try:
                os.posix_fadvise(handle, 0, 0, os.POSIX_FADV_DONTNEED)
            finally:
                os.close(handle)


def run(*args):
    out = subprocess.check_output([str(arg) for arg in args], text=True)
    return [json.loads(line) for line in out.splitlines()]


def command(case, *args):
    if case == "v9":
        return [EXAMPLES / "v9_campaign", WORLD, *args]
    return [EXAMPLES / "v10_campaign", WORLD, *args]


def main():
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    dirty = subprocess.check_output(
        ["git", "status", "--porcelain", "--", "crates"], text=True
    ).strip()
    if dirty:
        sys.exit("the sources differ from the commit:\n" + dirty)

    samples = []
    with (HERE / "raw.ndjson").open("w") as raw:
        for case, count in CASES:
            for sample in range(count):
                shutil.rmtree(WORLD.parent, ignore_errors=True)
                WORLD.parent.mkdir(parents=True)
                load = os.getloadavg()[0]
                if case == "v9":
                    lines = run(*command(case, TICKS))
                else:
                    durability = case.split("-")[1]
                    lines = run(*command(case, "w9", durability, TICKS, "default"))
                *ticks, summary = lines
                drop_from_cache(WORLD)
                uncached = run(*command(case, "open"))[0]
                cached = run(*command(case, "open"))[0]
                key = "history" if case == "v9" else "continuation"
                if uncached[key] != summary[key]:
                    sys.exit("the reopened world holds another state")
                for line in ticks:
                    raw.write(json.dumps({"case": case, "sample": sample, **line}) + "\n")
                ms = sorted(line["ms"] for line in ticks)
                record = {
                    "commit": commit,
                    "case": case,
                    "sample": sample,
                    "load": load,
                    "tick_median_ms": statistics.median(ms),
                    "tick_p95_ms": ms[int(len(ms) * 0.95) - 1],
                    "open_uncached_ms": uncached["open_ms"],
                    "open_cached_ms": cached["open_ms"],
                    **summary,
                }
                samples.append(record)
                (HERE / "summary.json").write_text(json.dumps(samples, indent=1) + "\n")
                print(json.dumps(record), flush=True)
    shutil.rmtree(WORLD.parent, ignore_errors=True)


if __name__ == "__main__":
    main()
