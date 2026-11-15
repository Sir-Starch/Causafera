"""Verify an extracted P0b3 report archive and print measured stage distributions.
Usage: python verify_overhead.py REPORT_ROOT [GOLDEN_NDJSON_GZ]
The optional golden verifies per-cell values against the independent P0b2b fixture.
"""
import gzip
import json
from pathlib import Path
from statistics import median
import sys

root = Path(sys.argv[1])
rows = [json.loads(line) for line in (root / "campaign.ndjson").read_text().splitlines()]
modes = ("native", "counted-off", "counted-on")
assert len(rows) == 9
assert {(r["repetition"], r["mode"]) for r in rows} == {(i, m) for i in range(3) for m in modes}
source_hashes, recipes = set(), set()
oracles = []
stages = {m: {} for m in modes}
for row in rows:
    assert row["exit_code"] == 0
    directory = root / row["label"]
    status = json.loads((directory / "status-0.json").read_text())
    assert status["status"] == "success" and status["exit_code"] == 0
    metadata = json.loads((directory / "metadata.json").read_text())
    assert (metadata["report_schema"], metadata["case"], metadata["ticks"], metadata["budget_seconds"]) == (2, "wet1", 1, 6)
    assert metadata["instrumented"] == (row["mode"] == "counted-on")
    source_hashes.add((directory / "source-blake3.txt").read_text().strip())
    records = [json.loads(line) for line in (directory / "sample-0.ndjson").read_text().splitlines()]
    worker = [r for r in records if r["event"] == "worker"]
    assert len(worker) == 1
    recipes.add(worker[0]["recipe_blake3"])
    complete = [r for r in records if r["event"] == "complete"]
    assert len(complete) == 1 and complete[0]["save_reopen_snapshot_equal"] is True and complete[0]["replayed_ticks"] == 0
    assert (directory / "sample-0.stderr").read_bytes() == b""
    oracle = [r for r in records if r["event"] == "tick_oracle"]
    assert len(oracle) == 1 and oracle[0]["residual"] == 0 and oracle[0]["hydrology_cells"] == 1024
    oracles.append(oracle[0])
    measured = [r for r in records if r["event"] == "stage"]
    assert {r["stage"] for r in measured} == {"bootstrap", "tick", "save", "shutdown", "open"}
    for stage in measured:
        assert stage["status"] == "success"
        values = [stage[k] for k in ("allocations", "allocated_bytes", "live_heap_bytes", "process_peak_heap_bytes")]
        if row["mode"] == "native":
            assert values == [None] * 4 and "no counting wrapper" in metadata["allocator"]
        else:
            assert all(isinstance(v, int) and v >= 0 for v in values)
        assert stage["process_cpu_ticks"] is not None and stage["memory"]["rss_kib"] is not None
        if row["mode"] != "counted-on":
            assert stage["costs"] is None
        elif stage["stage"] == "tick":
            timings = stage["costs"]["timings"]
            assert sum(t["exclusive_ns"] for t in timings.values()) == timings["runtime.tick"]["inclusive_ns"]
        stages[row["mode"]].setdefault(stage["stage"], []).append(stage["elapsed_ns"])
    stages[row["mode"]].setdefault("production_stage_sum", []).append(sum(r["elapsed_ns"] for r in measured))
assert len(source_hashes) == 1 and len(recipes) == 1
assert all(oracle == oracles[0] for oracle in oracles)
if len(sys.argv) > 2:
    golden = json.loads(gzip.decompress(Path(sys.argv[2]).read_bytes()).splitlines()[0])
    assert [f["storage"] for f in oracles[0]["water_cells"]] == [f["storage"] for f in golden["numeric"]["water"]]
    assert oracles[0]["anchors"] == golden["anchors"]["water"]
    assert oracles[0]["mana_total"] == sum(v for f in golden["numeric"]["mana"] for v in f["intensity"])
    assert int(oracles[0]["thermal_cell_energy"]) == sum(v for f in golden["numeric"]["thermal"] for v in f["energy"])
summary = {m: {label: {"samples_ns": values, "median_ns": median(values)} for label, values in entries.items()} for m, entries in stages.items()}
print(json.dumps({"complete": 9, "timeouts": 0, "source_blake3": next(iter(source_hashes)), "recipe_blake3": next(iter(recipes)), "stages": summary}, indent=2))
