"""Measure RuoYi 4.8.4's actual UserAgentUtils in fresh VMs, without starting MySQL."""
import argparse
import json
import os
from pathlib import Path
import re
from statistics import median
import subprocess
import tempfile
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[3]
SOURCE = Path(__file__).with_name("yauaa") / "SessionProbe.java"


def prepare(source, tmp):
    jar = tmp / "session.jar"
    paths = [tmp]
    with ZipFile(source) as boot, ZipFile(jar, "w") as probe:
        probe.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\n"
                       "Main-Class: org.springframework.boot.loader.JarLauncher\r\n"
                       "Start-Class: SessionProbe\r\n\r\n")
        index = boot.read("BOOT-INF/classpath.idx")
        probe.writestr("BOOT-INF/classpath.idx", index)
        order = [json.loads(line[2:]) for line in index.decode().splitlines() if line.startswith("- ")]
        libs = [n for n in boot.namelist() if n.startswith("BOOT-INF/lib/") and n.endswith(".jar")]
        if set(order) != set(libs):
            raise ValueError("RuoYi classpath index differs from its packaged dependencies")
        for i, name in enumerate(order):
            data = boot.read(name)
            probe.writestr(name, data)
            lib = tmp / f"{i}.jar"
            lib.write_bytes(data)
            paths.append(lib)
        cp = os.pathsep.join(map(str, paths))
        subprocess.run(["javac", "--release", "8", "-proc:none", "-cp", cp,
                        "-d", tmp, SOURCE], check=True)
        log = tmp / "logback.xml"
        log.write_text('<configuration><appender name="stdout" class="ch.qos.logback.core.ConsoleAppender">'
                       '<encoder><pattern>%relative %logger{24} %msg%n</pattern></encoder></appender>'
                       '<root level="info"><appender-ref ref="stdout"/></root></configuration>')
        for path in (tmp / "SessionProbe.class", log):
            probe.write(path, "BOOT-INF/classes/" + path.name)
    return jar, cp


def sample(cmd):
    result = subprocess.run(cmd, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                            text=True, timeout=240)
    log = result.stdout
    times = re.search(r"^YAUAA_NS (\d+) (\d+) (\d+) (\d+)$", log, re.M)
    expected = ("Yauaa 7.32.0", "Loaded 119 files", "Hashmap 197922, Ranges map:2964")
    if result.returncode or not times or not all(key in log for key in expected):
        raise RuntimeError(f"Unexpected Yauaa result from {cmd[0]}\n{log}")
    init, first, repeat, other = map(int, times.groups())
    return (init + first) / 1e9, init / 1e9, first / 1e9, repeat / 1e3, other / 1e6


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jar", type=Path, default=ROOT / "ruoyi-admin.jar")
    parser.add_argument("--tomato", type=Path, default=ROOT / "target/release/tomato")
    parser.add_argument("--baseline", type=Path, help="also measure a previous Tomato binary")
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--max-seconds", type=float, help="fail if Tomato cold median exceeds this")
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    with tempfile.TemporaryDirectory() as directory:
        jar, cp = prepare(args.jar, Path(directory))
        flags = ["-Xjit-tiered", "-Xmx512m", "-jar", jar]
        commands = {"Tomato": [args.tomato.resolve(), *flags],
                    "OpenJDK": ["java", "-Xmx512m", "-cp", cp, "SessionProbe"]}
        if args.baseline:
            commands["Baseline"] = [args.baseline.resolve(), *flags]
        results = {name: [] for name in commands}
        order = list(commands)
        print("vm,round,cold_s,clinit_s,first_parse_s,repeat_us,different_ms")
        for i in range(args.rounds):
            for name in order:
                values = sample(commands[name])
                results[name].append(values[0])
                print(name, i + 1, *values, sep=",", flush=True)
            order = order[1:] + order[:1]
        for name, values in results.items():
            print(f"{name} cold median {median(values):.3f}s")
        if args.max_seconds is not None and median(results["Tomato"]) > args.max_seconds:
            raise SystemExit("Tomato Yauaa cold median exceeded the requested limit")


if __name__ == "__main__":
    main()
