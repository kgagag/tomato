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
COLLECTIONS = {
    "ArrayList": "add iterate get",
    "LinkedList": "add iterate offer_poll",
    "Vector": "add iterate get",
    "HashSet": "add contains",
    "LinkedHashSet": "add contains",
    "TreeSet": "add contains",
    "HashMap": "put get overwrite",
    "LinkedHashMap": "put get overwrite",
    "TreeMap": "put get overwrite",
    "Hashtable": "put get overwrite",
    "ConcurrentHashMap": "put get overwrite",
    "ArrayDeque": "offer_poll",
    "PriorityQueue": "offer_poll",
    "ConcurrentLinkedQueue": "offer_poll",
}


def build(work, gson, generic=False, access=False, hashmap=False, collections=False,
          heap_paths=False, byte_io=False, concurrent_paths=False, hashmap_stages=False):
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
    if hashmap_stages:
        sources.append(HERE / "HashMapStages.java")
        main = "HashMapStages"
    if heap_paths:
        sources.append(HERE / "HeapPaths.java")
        main = "HeapPaths"
    if byte_io:
        sources.append(HERE / "ByteTransfers.java")
        main = "ByteTransfers"
    if concurrent_paths:
        sources.append(HERE / "ConcurrentPaths.java")
        main = "ConcurrentPaths"
    if collections:
        sources.append(HERE / "CollectionsBench.java")
        main = "CollectionsBench"
    classpath = ["-cp", gson] if gson else []
    # --release hides sun.misc.Unsafe. Use the same Java 8 API as the Unsafe tests.
    api = (["-source", "8", "-target", "8", "-bootclasspath", ROOT / "jre/lib/rt.jar"]
           if concurrent_paths else ["--release", "8"])
    subprocess.run(["javac", *api, "-encoding", "UTF-8", *classpath,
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


def run(jar, cases, tomato, jit, report="benchmark", groups=("run",), operations=None):
    vms = {"Tomato": [tomato], "Xint": ["java", "-Xint"], "OpenJDK": ["java"]}
    if jit == "quick":
        vms = {"TieredJIT": [tomato, "-Xjit-tiered"], "OpenJDK": ["java"]}
    elif jit:
        vms["TomatoJIT"] = [tomato, "-Xjit"]
    if jit == "tiered":
        vms["TieredJIT"] = [tomato, "-Xjit-tiered"]
    names = list(vms)
    results = {case: {vm: [] for vm in names} for case in ["startup", *cases]}
    checks = {}
    rows = []
    # Rotate launch order. Time a no-work main separately, including process exit.
    rounds = 1 if jit == "quick" else 3
    for startup, launches in [(True, 3 if jit == "quick" else 9), (False, rounds)]:
        for i in range(-1 if startup else 0, launches):
            offset = i % len(names)
            for vm in names[offset:] + names[:offset]:
                command = [*vms[vm], "-Xmx64m", "-jar", jar]
                if startup:
                    start = perf_counter_ns()
                    output = subprocess.check_output(command, cwd=ROOT, text=True, timeout=180)
                    elapsed = perf_counter_ns() - start
                    if output:
                        raise RuntimeError(f"{vm}: unexpected startup output {output!r}")
                    if i >= 0:
                        results["startup"][vm].append(elapsed)
                        rows.append([vm, "startup", i, 0, elapsed, 1, ""])
                    continue

                samples = {case: [] for case in cases}
                # A fresh JVM per collection keeps receiver profiles independent.
                for group in groups:
                    output = subprocess.check_output([*command, group], cwd=ROOT, text=True, timeout=180)
                    for line in output.splitlines():
                        case, duration, count, value = line.split()
                        duration, count = int(duration), int(count)
                        if (case not in samples or duration <= 0 or count <= 0
                                or checks.setdefault(case, value) != value):
                            raise RuntimeError(f"{vm}: invalid result {line}")
                        rows.append([vm, case, i, len(samples[case]), duration, count, value])
                        samples[case].append(duration / count)
                for case, values in samples.items():
                    if len(values) != 7:
                        raise RuntimeError(f"{vm}: {case} has {len(values)} samples")
                    results[case][vm].append(median(values))
                print(f"Run {i + 1}/{rounds} {vm} passed", flush=True)

    suffix = {False: "", True: "-jit", "tiered": "-tiered", "quick": "-quick"}[jit]
    path = ROOT / "target" / f"{report}{suffix}.csv"
    path.parent.mkdir(exist_ok=True)
    with path.open("w", newline="") as file:
        writer = csv.writer(file)
        writer.writerow(["vm", "case", "process", "sample", "elapsed_ns", "tasks", "checksum"])
        writer.writerows(rows)
    print("Raw samples:", path)

    def medians(case, timings):
        divisor = operations if operations and case != "startup" else 1e6
        return [median(timings[vm]) / divisor for vm in names]

    unit = "ns per operation (startup in ms)" if operations else "ms per task"
    width = max(14, max(map(len, cases)))
    if jit == "quick":
        print(f"Median {unit}")
        print(f"{'case':{width}} {'TieredJIT':>12} {'OpenJDK':>12}")
        for case, timings in results.items():
            tomato_time, java_time = medians(case, timings)
            print(f"{case:{width}} {tomato_time:12.6f} {java_time:12.6f}")
        return
    if jit == "tiered":
        print(f"Median {unit}. Speedup = -Xjit time / -Xjit-tiered time")
        print(f"{'case':{width}} {'Tomato':>11} {'TomatoJIT':>11} {'TieredJIT':>11} {'speedup':>9} {'JDK -Xint':>11} {'OpenJDK':>11}")
        for case, timings in results.items():
            t, x, j, compiled, tiered = medians(case, timings)
            print(f"{case:{width}} {t:11.6f} {compiled:11.6f} {tiered:11.6f} {compiled/tiered:8.2f}x {x:11.6f} {j:11.6f}")
        return
    if jit:
        print(f"Median {unit}. Speedup = Tomato interpreter time / Tomato JIT time")
        print(f"{'case':{width}} {'Tomato':>11} {'TomatoJIT':>11} {'speedup':>9} {'JDK -Xint':>11} {'OpenJDK':>11}")
        for case, timings in results.items():
            t, x, j, compiled = medians(case, timings)
            print(f"{case:{width}} {t:11.6f} {compiled:11.6f} {t/compiled:8.2f}x {x:11.6f} {j:11.6f}")
        return
    print(f"Median {unit}, ratios are Tomato time divided by HotSpot time")
    print(f"{'case':{width}} {'Tomato':>11} {'Xint':>11} {'OpenJDK':>11} {'vs Xint':>10} {'vs JIT':>10}")
    for case, timings in results.items():
        t, x, j = medians(case, timings)
        print(f"{case:{width}} {t:11.6f} {x:11.6f} {j:11.6f} {t/x:9.2f}x {t/j:9.2f}x")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, help="use an existing binary without rebuilding")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--jit", action="store_true", help="also measure the same Tomato binary with -Xjit")
    mode.add_argument("--quick", dest="jit", action="store_const", const="quick",
                      help="run one round with tiered Tomato and default HotSpot")
    mode.add_argument("--tiered", dest="jit", action="store_const", const="tiered",
                      help="compare -Xjit and -Xjit-tiered in the same run")
    scenario = parser.add_mutually_exclusive_group()
    scenario.add_argument("--gson", type=Path, help="include JSON parsing using a local Gson 2.9.0 JAR")
    scenario.add_argument("--generic", action="store_true", help="measure only user-defined Java classes")
    scenario.add_argument("--access", action="store_true", help="compare reads, ordinary and volatile field updates")
    scenario.add_argument("--hashmap", action="store_true", help="compare get, insertion, growth and replacement")
    scenario.add_argument("--hashmap-stages", action="store_true",
                          help="measure hashing, bucket lookup, chain traversal and writes in a small Java map")
    scenario.add_argument("--heap-paths", action="store_true",
                          help="compare mixed array access, allocation and unaligned byte copies")
    scenario.add_argument("--byte-io", action="store_true",
                          help="compare CRC32 and temporary file round trips on unaligned byte buffers")
    scenario.add_argument("--concurrent-paths", action="store_true",
                          help="isolate bucket access, CAS, monitors and ConcurrentHashMap growth")
    scenario.add_argument("--collections", nargs="?", const="all", metavar="CLASS",
                          choices=["all", *COLLECTIONS],
                          help="benchmark all collections or one of " + ", ".join(COLLECTIONS))
    args = parser.parse_args()
    if args.tomato is None:
        subprocess.run(["cargo", "build", "--locked", "--release", "--bin", "tomato"],
                       cwd=ROOT, check=True)
        args.tomato = ROOT / "target/release/tomato"
    tomato = args.tomato.resolve(strict=True)
    print("Tomato binary:", tomato, flush=True)
    subprocess.run(["java", "-version"], check=True)
    with tempfile.TemporaryDirectory() as temp:
        jar = build(Path(temp), args.gson, args.generic, args.access, args.hashmap,
                    collections=bool(args.collections), heap_paths=args.heap_paths, byte_io=args.byte_io,
                    concurrent_paths=args.concurrent_paths, hashmap_stages=args.hashmap_stages)
        if args.collections:
            groups = list(COLLECTIONS) if args.collections == "all" else [args.collections]
            cases = [f"{group}.{op}" for group in groups for op in COLLECTIONS[group].split()]
            report = "benchmark-collections"
            if args.collections != "all":
                report += "-" + args.collections
            run(jar, cases, tomato, args.jit, report, groups)
        elif args.concurrent_paths:
            run(jar, ["plain_read", "static_read", "tab_at", "set_tab", "cas_tab_pair", "cas_count", "monitor",
                      "mark_moved", "transfer", "put_sized", "put_grow"], tomato, args.jit,
                "benchmark-concurrent-paths", operations=4096)
        elif args.byte_io:
            run(jar, ["crc", "file"], tomato, args.jit, "benchmark-byte-io", (Path(temp) / "bytes.bin",))
        elif args.heap_paths:
            run(jar, ["array_fields", "new_ints", "new_refs", "odd_copy"],
                tomato, args.jit, "benchmark-heap-paths")
        elif args.hashmap_stages:
            run(jar, ["cached_hash", "spread", "bucket_index", "bucket_read", "node_match", "walk_chain",
                      "mini_get", "mini_get_equal", "jdk_get_equal", "new_node", "mini_insert", "mini_grow",
                      "mini_replace", *[f"{prefix}_chain_{n}" for n in (1, 2, 4)
                                        for prefix in ("walk", "mini", "jdk")]],
                tomato, args.jit, "benchmark-hashmap-stages", operations=4096)
        elif args.hashmap:
            run(jar, ["get", "put_grow", "put_presized", "put_replace"], tomato, args.jit,
                "benchmark-hashmap", operations=4096 if args.jit == "quick" else None)
        elif args.access:
            run(jar, ["local", "field", "getter", "array", "field_write", "field_update",
                      "volatile_update", "mixed_fields"], tomato, args.jit, "benchmark-access")
        elif args.generic:
            run(jar, ["find4096", "put256", "apply4096"], tomato, args.jit, "benchmark-generic")
        else:
            run(jar, CASES + (["gson"] if args.gson else []), tomato, args.jit)


if __name__ == "__main__":
    main()
