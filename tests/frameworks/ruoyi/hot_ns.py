"""Measure warmed-up Java operations using the ANTLR classes packaged in RuoYi."""
import argparse
import csv
from pathlib import Path
from statistics import median
import subprocess
import tempfile
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[3]
SOURCE = Path(__file__).with_name("yauaa") / "HotNs.java"
CASES = "intArray MathMax setGetState arrayGet arrayIter linkedIter mapGet tokenType bufferGet streamLA".split()


def build(ruoyi, tmp):
    library = tmp / "yauaa.jar"
    jar = tmp / "hot.jar"
    with ZipFile(ruoyi) as boot:
        names = [n for n in boot.namelist() if n.startswith("BOOT-INF/lib/yauaa-") and n.endswith(".jar")]
        if len(names) != 1:
            raise ValueError(f"Expected one Yauaa library in {ruoyi}, found {names}")
        library.write_bytes(boot.read(names[0]))
    subprocess.run(["javac", "--release", "8", "-proc:none", "-cp", library, "-d", tmp, SOURCE], check=True)
    with ZipFile(library) as src, ZipFile(jar, "w") as dest:
        dest.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nMain-Class: HotNs\r\n\r\n")
        dest.write(tmp / "HotNs.class", "HotNs.class")
        for name in src.namelist():
            if name.startswith("nl/basjes/parse/useragent/") and name.endswith(".class"):
                dest.writestr(name, src.read(name))
    return jar


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jar", type=Path, default=ROOT / "ruoyi-admin.jar")
    parser.add_argument("--tomato", type=Path, default=ROOT / "target/release/tomato")
    parser.add_argument("--baseline", type=Path, help="optional previous Tomato binary")
    parser.add_argument("--rounds", type=int, default=6)
    parser.add_argument("--csv", type=Path, default=ROOT / "target/hot-ns.csv")
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    commands = {"Tomato": [args.tomato.resolve(), "-Xjit-tiered"], "OpenJDK": ["java"]}
    if args.baseline:
        commands["Baseline"] = [args.baseline.resolve(), "-Xjit-tiered"]
    checks = {}
    results = {case: {vm: [] for vm in commands} for case in CASES}
    with tempfile.TemporaryDirectory() as work:
        jar = build(args.jar, Path(work))
        args.csv.parent.mkdir(parents=True, exist_ok=True)
        with args.csv.open("w", newline="") as output:
            writer = csv.writer(output)
            writer.writerow(["vm", "process", "case", "sample", "elapsed_ns", "count", "checksum", "ns_op"])
            for i in range(args.rounds):
                order = list(commands)
                if len(order) > 2 and (i // len(order)) % 2:
                    order.reverse()
                offset = i % len(order)
                for vm in order[offset:] + order[:offset]:
                    cmd = [*commands[vm], "-Xmx512m", "-jar", jar]
                    raw = subprocess.check_output(cmd, cwd=ROOT, text=True, timeout=120)
                    samples = {case: [] for case in CASES}
                    for line in raw.splitlines():
                        case, index, elapsed, count, value = line.split()
                        if (case not in samples or int(index) != len(samples[case]) or int(elapsed) <= 0
                                or int(count) != 1048576 or checks.setdefault(case, value) != value):
                            raise ValueError(f"Unexpected {vm} sample {line}")
                        ns = int(elapsed) / int(count)
                        samples[case].append(ns)
                        writer.writerow([vm, i + 1, case, index, elapsed, count, value, ns])
                    for case, values in samples.items():
                        if len(values) != 7:
                            raise ValueError(f"Missing {vm} samples for {case}")
                        results[case][vm].append(median(values))
                    for group in (("intArray", "setGetState", "arrayGet", "arrayIter", "linkedIter", "mapGet"),
                                  ("tokenType", "bufferGet", "streamLA")):
                        if len({checks[k] for k in group}) != 1:
                            raise ValueError(f"Different checksums for {group}")
    print("ns/op", *commands, sep=",")
    for case, data in results.items():
        print(case, *(f"{median(data[vm]):.3f}" for vm in commands), sep=",")


if __name__ == "__main__":
    main()
