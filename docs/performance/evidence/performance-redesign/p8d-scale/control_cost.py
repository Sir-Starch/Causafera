import subprocess, statistics
old = "target/p0-control/release/examples/control_cost"
new = "target/release/examples/control_cost"
for case, warm, ticks in [("w0", 16, 2048), ("wa", 16, 128)]:
    runs = [("control", old, "legacy"), ("head legacy", new, "legacy"), ("head v10", new, "v10")]
    samples = {name: [] for name, *_ in runs}
    for round in range(9):
        order = runs[round % 3:] + runs[:round % 3]
        for name, binary, engine in order:
            out = subprocess.run([binary, case, engine, str(warm), str(ticks)],
                                 check=True, capture_output=True, text=True).stdout
            samples[name].append(float(out))
    base = statistics.median(samples["control"])
    for name, values in samples.items():
        median = statistics.median(values)
        print(f"{case} {name:<12} median {median:.4f} ms  min {min(values):.4f}  "
              f"max {max(values):.4f}  against control {100 * (median / base - 1):+.1f}%")
