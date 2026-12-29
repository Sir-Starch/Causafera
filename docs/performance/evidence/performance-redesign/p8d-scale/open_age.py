import subprocess, sys, time
base = sys.argv[1]
times = {100: [], 10000: []}
for _ in range(100):
    for n in times:
        start = time.perf_counter()
        subprocess.run(["target/release/causafera", "open", "--path", f"{base}/h{n}"],
                       check=True, stdout=subprocess.DEVNULL)
        times[n].append((time.perf_counter() - start) * 1000)
for n, values in times.items():
    values.sort()
    print(f"{n}: median {values[49]:.2f} ms  p95 {values[94]:.2f} ms")
print(f"p95 ratio {times[10000][94] / times[100][94]:.2f}")
