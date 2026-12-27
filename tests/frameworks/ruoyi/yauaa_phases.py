"""Compare isolated Yauaa stages from RuoYi on Tomato and OpenJDK, without starting RuoYi."""
import argparse
import csv
from io import BytesIO
import os
from pathlib import Path
import re
from statistics import median
import subprocess
import tempfile
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[3]
SRC = Path(__file__).with_name("yauaa")
EXPANSION_GROUPS = ["paths0to1", "paths2to9", "paths10to99", "paths100to999", "paths1000plus"]
CASES = {
    "rules": ["resources", "compose", "yamlToConfig", "matcherBuild"],
    "matchers": ["expression", "evaluator", "informPath", "initOther"],
    "parse": ["initControl", "firstChrome", "nextFirefox", "cacheHit"],
    "detail": ["composeWithProbe", "fetchMoreTokens", "pathWithProbe", "informMeAbout"],
    "pathControl": ["pathControl"],
    "index": ["expandAndCapture", "lowerCase", "computeIfAbsent", "setAdd", *EXPANSION_GROUPS],
}
PATCH = {
    "rules": ["config/ConfigLoader", "analyze/UserAgentStringMatchMaker"],
    "matchers": ["analyze/MatcherAction"],
    "parse": [],
    "detail": ["config/ConfigLoader", "analyze/MatcherAction", "analyze/UserAgentStringMatchMaker",
               "yauaa/shaded/org/yaml/snakeyaml/scanner/ScannerImpl"],
    "pathControl": ["analyze/MatcherAction", "analyze/UserAgentStringMatchMaker"],
    "index": ["analyze/MatcherAction", "analyze/UserAgentStringMatchMaker"],
}


def build(source, tmp, modes):
    with ZipFile(source) as boot:
        libs = [n for n in boot.namelist() if n.startswith("BOOT-INF/lib/") and n.endswith(".jar")]
        ua = "BOOT-INF/lib/yauaa-7.32.0.jar"
        core, = [n for n in libs if n.startswith("BOOT-INF/lib/spring-core-")]
        for name in (ua, core):
            (tmp / Path(name).name).write_bytes(boot.read(name))
        cp = os.pathsep.join(str(tmp / Path(n).name) for n in (ua, core))
        subprocess.run(["javac", "--release", "8", "-proc:none", "-cp", cp, "-d", tmp,
                        SRC / "PhaseProbe.java", SRC / "IndexProbe.java", SRC / "PhaseWeaver.java"], check=True)
        for mode in modes:
            data = boot.read(ua)
            if PATCH[mode]:
                data = instrument(data, mode, tmp, cp)
            # Both VMs get the same executable archive and the same rule resources.
            with ZipFile(tmp / (mode + ".jar"), "w") as jar:
                jar.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\n"
                             "Main-Class: org.springframework.boot.loader.JarLauncher\r\n"
                             "Start-Class: PhaseProbe\r\n\r\n")
                for path in boot.namelist():
                    if path.startswith("org/springframework/boot/loader/") or path == "BOOT-INF/classpath.idx":
                        jar.writestr(path, boot.read(path))
                jar.writestr("BOOT-INF/classes/", b"")
                jar.write(tmp / "PhaseProbe.class", "BOOT-INF/classes/PhaseProbe.class")
                jar.write(tmp / "IndexProbe.class", "BOOT-INF/classes/IndexProbe.class")
                jar.writestr("BOOT-INF/classes/logback.xml", '<configuration><appender name="out" '
                             'class="ch.qos.logback.core.ConsoleAppender"><encoder><pattern>%msg%n</pattern>'
                             '</encoder></appender><root level="info"><appender-ref ref="out"/></root></configuration>')
                for name in libs:
                    jar.writestr(name, data if name == ua else boot.read(name))


def instrument(data, mode, tmp, cp):
    out = BytesIO()
    with ZipFile(BytesIO(data)) as lib, ZipFile(out, "w") as copy:
        patches = {}
        for name in PATCH[mode]:
            path = "nl/basjes/parse/useragent/" + name + ".class"
            patches[path] = tmp / Path(path).name
            patches[path].write_bytes(lib.read(path))
        subprocess.run(["java", "-cp", cp + os.pathsep + str(tmp), "PhaseWeaver", mode,
                        *patches.values()], check=True)
        for entry in lib.infolist():
            path = entry.filename
            copy.writestr(entry, patches[path].read_bytes() if path in patches else lib.read(path))
    return out.getvalue()


def sample(command, tmp, mode):
    run = subprocess.run([*command, "-Xmx512m", "-jar", tmp / (mode + ".jar"), mode],
                         cwd=ROOT, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=180)
    log = run.stdout
    rows = re.findall(r"^PHASE (\w+) (\d+) (\d+)$", log, re.M)
    registrations = {}
    if mode == "index":
        groups = re.findall(r"^GROUP (\w+) (\d+) (\d+) (\d+)$", log, re.M)
        for phase, elapsed, roots, writes in groups:
            rows.append((phase, elapsed, roots))
            registrations[phase] = int(writes)
        if (not rows or sum(int(g[1]) for g in groups) != int(rows[0][1])
                or sum(int(g[2]) for g in groups) != 4888 or sum(registrations.values()) != 292429):
            raise RuntimeError(f"Incomplete expansion groups\n{log[-1000:]}")
    # The index probe defers registration until after Yauaa prints its startup stats.
    keys = 0 if mode == "index" else 197922
    initialized = f"Hashmap {keys}, Ranges map:2964" in log
    if (run.returncode or [r[0] for r in rows] != CASES[mode] or "Loaded 119 files" not in log
            or initialized != (mode != "rules")):
        raise RuntimeError(f"Invalid {command[0]} {mode} probe\n{log[-3000:]}")
    signature = None
    if mode in ("index", "pathControl"):
        match = re.search(r"^INDEX 197922 (\d+) (-?\d+)$", log, re.M)
        if not match:
            raise RuntimeError(f"Missing index signature\n{log[-1000:]}")
        signature = match.group(0)
    return [(phase, int(ns), int(count)) for phase, ns, count in rows], signature, registrations


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jar", type=Path, default=ROOT / "ruoyi-admin.jar")
    parser.add_argument("--tomato", type=Path, default=ROOT / "target/release/tomato")
    parser.add_argument("--baseline", type=Path, help="compare an earlier Tomato build with the same JVM flags")
    parser.add_argument("--rounds", type=int, default=4)
    parser.add_argument("--mode", choices=CASES, help="index includes a control, detail uses nested timers")
    parser.add_argument("--csv", type=Path)
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    modes = [args.mode] if args.mode else ["rules", "matchers", "parse"]
    if args.mode == "index":
        modes = ["pathControl", "index"]
    if args.csv is None:
        args.csv = ROOT / "target" / ("yauaa-" + (args.mode or "phases") + ".csv")
    commands = {"Tomato": [args.tomato.resolve(), "-Xjit-tiered"], "OpenJDK": ["java"]}
    if args.baseline:
        commands["Baseline"] = [args.baseline.resolve(), "-Xjit-tiered"]
    results = {phase: {vm: [] for vm in commands} for mode in modes for phase in CASES[mode]}
    counts = {}
    writes = {}
    signature = None
    with tempfile.TemporaryDirectory() as directory:
        tmp = Path(directory)
        build(args.jar, tmp, modes)
        args.csv.parent.mkdir(parents=True, exist_ok=True)
        with args.csv.open("w", newline="") as output:
            writer = csv.writer(output)
            extra = ["registrations"] if args.mode == "index" else []
            writer.writerow(["vm", "round", "group", "phase", "elapsed_ns", "count", "ns_op", *extra])
            for i in range(args.rounds):
                for j, mode in enumerate(modes):
                    for vm in list(commands)[::(-1 if (i + j) % 2 else 1)]:
                        rows, current, registrations = sample(commands[vm], tmp, mode)
                        if current is not None:
                            if signature is None:
                                signature = current
                                print(signature, flush=True)
                            if current != signature:
                                raise ValueError(f"Index mismatch for {vm} {mode}: {current} != {signature}")
                        for phase, ns, count in rows:
                            if counts.setdefault(phase, count) != count:
                                raise ValueError(f"Inconsistent work count for {phase}")
                            n = registrations.get(phase, "")
                            if writes.setdefault(phase, n) != n:
                                raise ValueError(f"Inconsistent registration count for {phase}")
                            writer.writerow([vm, i + 1, mode, phase, ns, count, ns / count] + ([n] if extra else []))
                            results[phase][vm].append(ns)
                        output.flush()
                        print(i + 1, vm, mode, *[f"{p}={n/1e6:.3f}ms" for p, n, _ in rows], flush=True)
    if args.mode == "index":
        print("Expansion groups are subsets of expandAndCapture. Registrations per group:", registrations)
    print("phase", "count", *(vm + "_ms" for vm in commands), "ratio", *(vm + "_ns_op" for vm in commands), sep=",")
    for phase, data in results.items():
        times = [median(data[vm]) for vm in commands]
        n = counts[phase]
        print(phase, n, *(f"{t/1e6:.3f}" for t in times), f"{times[0]/times[1]:.2f}",
              *(f"{t/n:.1f}" for t in times), sep=",")


if __name__ == "__main__":
    main()
