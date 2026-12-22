"""Run the same Java 8 benchmark JAR on Tomato, HotSpot -Xint and default HotSpot."""
import argparse
import csv
from pathlib import Path
from statistics import median
import subprocess
import tempfile
from time import perf_counter_ns
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CASES = "arithmetic static_call fib20 array_sum arraycopy sort objects hashmap string".split()


def build(work, gson, generic=False, access=False, hashmap=False):
    sources = [HERE / "Benchmark.java", HERE / "Compare.java"]
    main = "Compare"
    if gson:
        sources.append(HERE / "GsonBench.java")
        main = "GsonBench"
    if generic:
        sources.extend([HERE / "GenericBench.java", HERE.parent / "jit/GenericProbe.java"])
        main = "GenericBench"
    if access:
        sources.append(HERE / "AccessCost.java")
        main = "AccessCost"
    if hashmap:
        sources.append(HERE / "HashMapBench.java")
        main = "HashMapBench"
    classpath = ["-cp", gson] if gson else []
    subprocess.run(["javac", "--release", "8", "-encoding", "UTF-8", *classpath,
                    "-d", work, *sources], check=True)
    jar = work / "compare.jar"
    with ZipFile(jar, "w") as out:
        out.writestr("META-INF/MANIFEST.MF", f"Manifest-Version: 1.0\r\nMain-Class: {main}\r\n\r\n")
        for file in work.glob("*.class"):
            out.write(file, file.name)
        if gson:
            with ZipFile(gson) as library:
                for name in library.namelist():
                    if name.startswith("com/google/gson/") and name.endswith(".class"):
                        out.writestr(name, library.read(name))
    return jar


def run(jar, cases, tomato, jit, report="benchmark"):
    vms = {"Tomato": [tomato], "Xint": ["java", "-Xint"], "OpenJDK": ["java"]}
    if jit:
        vms["TomatoJIT"] = [tomato, "-Xjit"]
    names = list(vms)
    results = {case: {vm: [] for vm in names} for case in ["startup", *cases]}
    checks = {}
    rows = []
    # Rotate launch order. Time a no-work main separately, including process exit.
    for startup, launches in [(True, 9), (False, 3)]:
        for i in range(-1 if startup else 0, launches):
            offset = i % len(names)
            for vm in names[offset:] + names[:offset]:
                command = [*vms[vm], "-Xmx64m", "-jar", jar]
                if not startup:
                    command.append("run")
                start = perf_counter_ns()
                output = subprocess.check_output(command, cwd=ROOT, text=True, timeout=180)
                elapsed = perf_counter_ns() - start
                if startup:
                    if output:
                        raise RuntimeError(f"{vm}: unexpected startup output {output!r}")
                    if i >= 0:
                        results["startup"][vm].append(elapsed)
                        rows.append([vm, "startup", i, 0, elapsed, 1, ""])
                    continue

                samples = {case: [] for case in cases}
                for line in output.splitlines():
                    case, duration, count, value = line.split()
                    duration, count = int(duration), int(count)
                    if duration <= 0 or count <= 0 or checks.setdefault(case, value) != value:
                        raise RuntimeError(f"{vm}: invalid result {line}")
                    rows.append([vm, case, i, len(samples[case]), duration, count, value])
                    samples[case].append(duration / count)
                for case, values in samples.items():
                    if len(values) != 7:
                        raise RuntimeError(f"{vm}: {case} has {len(values)} samples")
                    results[case][vm].append(median(values))
                print(f"Run {i + 1}/3 {vm} passed", flush=True)

    path = ROOT / "target" / (report + ("-jit.csv" if jit else ".csv"))
    path.parent.mkdir(exist_ok=True)
    with path.open("w", newline="") as file:
        writer = csv.writer(file)
        writer.writerow(["vm", "case", "process", "sample", "elapsed_ns", "tasks", "checksum"])
        writer.writerows(rows)
    print("Raw samples:", path)
    if jit:
        print("Median ms per task. Speedup = Tomato interpreter time / Tomato JIT time")
        print(f"{'case':14} {'Tomato':>11} {'TomatoJIT':>11} {'speedup':>9} {'JDK -Xint':>11} {'OpenJDK':>11}")
        for case, timings in results.items():
            t, x, j, compiled = [median(timings[vm]) / 1e6 for vm in names]
            print(f"{case:14} {t:11.6f} {compiled:11.6f} {t/compiled:8.2f}x {x:11.6f} {j:11.6f}")
        return
    print("Median time per task (ms), ratios are Tomato time divided by HotSpot time")
    print(f"{'case':14} {'Tomato':>11} {'Xint':>11} {'OpenJDK':>11} {'vs Xint':>10} {'vs JIT':>10}")
    for case, timings in results.items():
        t, x, j = [median(timings[vm]) / 1e6 for vm in names]
        print(f"{case:14} {t:11.6f} {x:11.6f} {j:11.6f} {t/x:9.2f}x {t/j:9.2f}x")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, help="use an existing binary without rebuilding")
    parser.add_argument("--jit", action="store_true", help="also measure the same Tomato binary with -Xjit")
    scenario = parser.add_mutually_exclusive_group()
    scenario.add_argument("--gson", type=Path, help="include JSON parsing using a local Gson 2.9.0 JAR")
    scenario.add_argument("--generic", action="store_true", help="measure only user-defined Java classes")
    scenario.add_argument("--access", action="store_true", help="compare local, field, getter and array reads")
    scenario.add_argument("--hashmap", action="store_true", help="compare get, insertion, growth and replacement")
    args = parser.parse_args()
    if args.tomato is None:
        subprocess.run(["cargo", "build", "--locked", "--release", "--bin", "tomato"],
                       cwd=ROOT, check=True)
        args.tomato = ROOT / "target/release/tomato"
    tomato = args.tomato.resolve(strict=True)
    print("Tomato binary:", tomato, flush=True)
    subprocess.run(["java", "-version"], check=True)
    with tempfile.TemporaryDirectory() as temp:
        jar = build(Path(temp), args.gson, args.generic, args.access, args.hashmap)
        if args.hashmap:
            run(jar, ["get", "put_grow", "put_presized", "put_replace"], tomato, args.jit, "benchmark-hashmap")
        elif args.access:
            run(jar, ["local", "field", "getter", "array"], tomato, args.jit, "benchmark-access")
        elif args.generic:
            run(jar, ["find4096", "put256", "apply4096"], tomato, args.jit, "benchmark-generic")
        else:
            run(jar, CASES + (["gson"] if args.gson else []), tomato, args.jit)


if __name__ == "__main__":
    main()
