"""Measure two Yauaa expansion trees, without creating the analyzer or parsing a UA."""
import argparse
import csv
from io import BytesIO
from pathlib import Path
from statistics import median
import subprocess
import tempfile
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[3]
SOURCE = Path(__file__).with_name("yauaa") / "PathNs.java"
MAIN = "nl.basjes.parse.useragent.analyze.PathNs"
CASES = ("yauaa mapLambda lambda direct cacheText cacheRange cacheBoth suffix buffer "
         "tokenText buildStep concatStep lowerCase loop recursive rangeVisit yauaaCachedToken").split()
BUILDER_CASES = ("original preSized reuse preDigits twoStrings concat newBuilder newChars "
                 "ensureCapacity appendChar appendInt appendDigitText appendName appendPrefix "
                 "appendAll toString getChars arraycopy copyOf charParens sizedCharParens "
                 "appendOne copy1 copy2 copy16 copy17").split()


def build(source, tmp, builder=False):
    library = tmp / "yauaa.jar"
    jar = tmp / "path.jar"
    with ZipFile(source) as boot:
        library.write_bytes(boot.read("BOOT-INF/lib/yauaa-7.32.0.jar"))
        log, = [n for n in boot.namelist() if n.startswith("BOOT-INF/lib/log4j-api-")]
        logging = BytesIO(boot.read(log))
    sources = [SOURCE, SOURCE.with_name("BuilderNs.java")] if builder else [SOURCE]
    main_class = MAIN.replace("PathNs", "BuilderNs") if builder else MAIN
    subprocess.run(["javac", "--release", "8", "-proc:none", "-cp", library,
                    "-d", tmp, *sources], check=True)
    with ZipFile(jar, "w") as dest:
        dest.writestr("META-INF/MANIFEST.MF", f"Manifest-Version: 1.0\r\nMain-Class: {main_class}\r\n\r\n")
        for src in sources:
            for path in tmp.rglob(src.stem + "*.class"):
                dest.write(path, path.relative_to(tmp))
        for dep in (library, logging):
            with ZipFile(dep) as src:
                for name in src.namelist():
                    if name.startswith(("nl/basjes/", "org/apache/logging/")) and name.endswith(".class"):
                        dest.writestr(name, src.read(name))
    return jar


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jar", type=Path, default=ROOT / "ruoyi-admin.jar")
    parser.add_argument("--tomato", type=Path, default=ROOT / "target/release/tomato")
    parser.add_argument("--baseline", type=Path, help="compare an earlier Tomato build with the same JVM flags")
    parser.add_argument("--rounds", type=int, default=4)
    parser.add_argument("--builder", action="store_true", help="isolate StringBuilder and array operations")
    parser.add_argument("--jdk-controls", action="store_true",
                        help="include OpenJDK without concat optimization or compact strings alongside the baseline")
    parser.add_argument("--csv", type=Path)
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    commands = {"Tomato": [args.tomato.resolve(), "-Xjit-tiered"], "OpenJDK": ["java"]}
    cases = BUILDER_CASES if args.builder else CASES
    if args.baseline:
        commands["Baseline"] = [args.baseline.resolve(), "-Xjit-tiered"]
    if args.jdk_controls or (args.builder and not args.baseline):
        commands["NoConcatOpt"] = ["java", "-XX:-OptimizeStringConcat"]
        commands["NoCompact"] = ["java", "-XX:-CompactStrings"]
    if args.csv is None:
        args.csv = ROOT / "target" / ("yauaa-builder-ns.csv" if args.builder else "yauaa-path-ns.csv")
    checks = {}
    results = {case: {vm: [] for vm in commands} for case in cases}
    args.csv.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as directory, args.csv.open("w", newline="") as output:
        jar = build(args.jar, Path(directory), args.builder)
        writer = csv.writer(output)
        writer.writerow(["vm", "round", "case", "sample", "elapsed_ns", "count", "checksum", "ns_op"])
        for i in range(args.rounds):
            order = list(commands)
            # Keep OpenJDK between the two builds, reversing their order every round.
            if args.baseline and i % 2:
                order.reverse()
            start = 0 if args.baseline else i % len(order)
            for vm in order[start:] + order[:start]:
                run = subprocess.run([*commands[vm], "-Xmx512m", "-jar", jar], cwd=ROOT,
                                     text=True, capture_output=True, timeout=180)
                if run.returncode:
                    raise RuntimeError(run.stdout[-1000:] + run.stderr[-2000:])
                samples = {case: [] for case in cases}
                for line in run.stdout.splitlines():
                    case, index, elapsed, count, digest = line.split()
                    if (case not in samples or int(index) != len(samples[case]) or int(elapsed) <= 0
                            or checks.setdefault(case, (count, digest)) != (count, digest)):
                        raise ValueError(f"Bad {vm} result: {line}")
                    ns = int(elapsed) / int(count)
                    samples[case].append(ns)
                    writer.writerow([vm, i + 1, case, index, elapsed, count, digest, ns])
                for case, values in samples.items():
                    if len(values) != 9:
                        raise ValueError(f"Missing samples for {case}")
                    results[case][vm].append(median(values))
                output.flush()
                print(i + 1, vm, *(f"{case}={median(samples[case]):.1f}" for case in cases), flush=True)
    print("case", *(vm + "_ns" for vm in commands), "Tomato/OpenJDK", sep=",")
    for case, data in results.items():
        values = [median(data[vm]) for vm in commands]
        print(case, *(f"{v:.2f}" for v in values), f"{values[0]/values[1]:.2f}", sep=",")


if __name__ == "__main__":
    main()
