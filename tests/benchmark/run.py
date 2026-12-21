"""Measure a release build with the installed runtime. No third-party dependencies."""
import argparse
from pathlib import Path
from statistics import median
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
SOURCE = Path(__file__).with_name("Benchmark.java")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "target/release/tomato")
    parser.add_argument("--jit", action="store_true", help="enable Tomato's method and loop JIT")
    parser.add_argument("--rounds", type=int, default=20000)
    parser.add_argument("--samples", type=int, default=5)
    args = parser.parse_args()
    if args.rounds <= 0 or args.samples <= 0:
        parser.error("rounds and samples must be positive")
    if args.tomato == ROOT / "target/release/tomato":
        subprocess.run(["cargo", "build", "--release", "--locked"], cwd=ROOT, check=True)

    expected = 1
    for _ in range(args.rounds):
        expected = (expected * 31 + 7) & 0xffffffff
    options = ["-Xjit"] if args.jit else []
    with tempfile.TemporaryDirectory() as temp:
        jar = Path(temp) / "bench.jar"
        subprocess.run(["javac", "--release", "8", "-d", temp, SOURCE.resolve()], check=True)
        subprocess.run(["jar", "cfe", jar, "Benchmark", "Benchmark.class", "Benchmark$Box.class"],
                       cwd=temp, check=True)
        output = subprocess.check_output([args.tomato.resolve(), *options, "-Xmx4m", "-jar", jar,
                                          str(args.rounds), str(args.samples)],
                                         cwd=ROOT, timeout=180, text=True)

    times = {"arithmetic": [], "call": [], "allocation": []}
    for line in output.splitlines():
        name, elapsed, value = line.split()
        if int(value) & 0xffffffff != expected or int(elapsed) <= 0:
            raise SystemExit("Invalid sample " + line)
        times[name].append(int(elapsed))
    print(f"{args.samples} samples, {args.rounds} iterations each, one warmup excluded")
    for name, values in times.items():
        if len(values) != args.samples + 1:
            raise SystemExit("Unexpected sample count for " + name)
        print(f"{name:12} median {median(values[1:]) / args.rounds:9.1f} ns/iteration")


if __name__ == "__main__":
    main()
