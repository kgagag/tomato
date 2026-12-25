"""Check the real heap first, then compare two 32-bit write strategies in isolation."""
from collections import defaultdict
from pathlib import Path
from statistics import median
import subprocess

ROOT = Path(__file__).resolve().parents[2]
CARGO = ["cargo", "test", "--locked", "--release", "--lib"]
EXPERIMENT = "runtime::heap::atomic_bench::compare_atomic_widths"


def main():
    subprocess.run([*CARGO, "runtime::heap::"], cwd=ROOT, check=True)
    samples = defaultdict(dict)
    for run in range(1, 4):
        print(f"Heap experiment {run}")
        result = subprocess.run([*CARGO, EXPERIMENT, "--", "--exact", "--ignored", "--nocapture"],
                                cwd=ROOT, text=True, stdout=subprocess.PIPE)
        print(result.stdout, end="")
        result.check_returncode()
        for line in result.stdout.splitlines():
            if line.startswith(("store,", "cas,")):
                op, case, nth, layout, rate, p99, retries = line.split(",")
                group = samples[op, case, layout]
                key = run, int(nth)
                if key in group:
                    raise RuntimeError(f"Duplicate measurement: {line}")
                group[key] = float(rate), float(p99), float(retries)

    expected = {(run, nth) for run in range(1, 4) for nth in range(1, 11)}
    print("Medians over 3 x 10 rounds. Throughput in million writes/s, P99 in us per 256 writes.")
    print("operation  offsets       A rate   B rate     A/B    A P99   B P99   B retries/1000")
    for op in ("store", "cas"):
        for case in ("single", "adjacent", "next_word", "separate"):
            a, b = samples[op, case, "A"], samples[op, case, "B"]
            if a.keys() != expected or b.keys() != expected:
                raise RuntimeError(f"Incomplete rounds for {op} {case}")
            rate_a, p99_a, _ = map(median, zip(*a.values()))
            rate_b, p99_b, retries = map(median, zip(*b.values()))
            print(f"{op:10} {case:11} {rate_a:8.2f} {rate_b:8.2f} {rate_a/rate_b:7.2f}"
                  f" {p99_a:8.2f} {p99_b:7.2f} {retries:16.2f}")
    print("Heap access: 8 paired cases, 3 runs of 10 rounds each")


if __name__ == "__main__":
    main()
