"""Run Tomato's existing test suites and keep independent results for each group."""

import argparse
from collections import Counter
from datetime import datetime
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

from frameworks.run import GROUPS, ROOT, dependency

PYTHON = [sys.executable, "-B", "-u"]
REPORTS = ROOT / "target/test-results"
DB_KEYS = ("DB_URL", "DB_USERNAME", "DB_PASSWORD")
SPRING = ("core", "jcl", "beans", "aop", "expression", "context")


def suites(args):
    """Keep the original scripts responsible for the assertions and test data."""
    vm = ["--tomato", args.tomato or ROOT / "target/release/tomato"]
    download = ["--download"] if args.download else []

    def probe(script, *options):
        return [*PYTHON, "tests/" + script + ".py", *vm, *options]

    def framework(script, *options):
        return probe("frameworks/" + script, *download, *options)

    return {
        "fmt": ["cargo", "fmt", "--all", "--", "--check"],
        "clippy": ["cargo", "clippy", "--locked", "--all-targets", "--", "-D", "warnings"],
        "rust": ["cargo", "test", "--locked", "--no-fail-fast"],
        "rust-release": ["cargo", "test", "--locked", "--release", "--no-fail-fast"],
        "java": probe("test_reports", "--loopback"),
        "diff": probe("differential", "--timeout", "90"),
        "classloader": probe("classloader/run"),
        "threads": probe("thread_demos"),
        "platform": probe("platform/run"),
        "concurrency": probe("concurrency/run", "--rounds", "0"),
        "concurrent-gc": probe("concurrency/run", "--rounds", "0", "--concurrent-gc"),
        "gc-stress": probe("concurrency/run", "--stress-gc", "1800"),
        "jit": probe("jit"),
        "unsafe": probe("unsafe"),
        "fastjson": probe("unsafe", "--fastjson-only"),
        "https": probe("https/run"),
        **{group.lower(): framework("run", "--group", group) for group in GROUPS},
        "netty": framework("netty_check"),
        "redis": framework("redis_check"),
        "lettuce": framework("redis_netty", "--client", "lettuce"),
        "redisson": framework("redis_netty", "--client", "redisson"),
        "boot": framework("boot"),
        "boot-nested": framework("boot", "--nested"),
        "boot-redis": framework("boot", "--redis"),
        "boot-nested-redis": framework("boot", "--nested", "--redis"),
        "boot-nested-lettuce": framework("boot", "--nested", "--lettuce"),
        "jdbc": framework("jdbc"),
        "jdbc-transactions": framework("jdbc", "--transactions"),
        "ruoyi": [*PYTHON, "tests/frameworks/ruoyi/check.py", "--port", str(args.ruoyi_port or 8090)],
        "ruoyi-startup": probe("frameworks/ruoyi/startup", "--mode", "Xjit-tiered",
                               "--port", str(args.ruoyi_port or 8090)),
        "bench-basic": probe("benchmark/run", "--jit"),
        "bench-heap": [*PYTHON, "tests/benchmark/heap_access.py"],
        "bench-gc": probe("concurrency/run", "--benchmark-gc", "--rounds", "5"),
        "bench-concurrency": probe("concurrency/run", "--benchmark-only"),
        "bench": probe("benchmark/compare", "--tiered"),
        **{"bench-" + group: probe("benchmark/compare", "--tiered", "--" + group)
           for group in ("hashmap", "access", "generic", "collections")},
    }


def disabled(name, args):
    if args.only:
        return ""
    if name.startswith("bench") and not args.bench:
        return "--bench"
    if name == "jdbc" and not args.jdbc:
        return "--jdbc"
    if name == "ruoyi" and not args.ruoyi_port:
        return "--ruoyi-port PORT"
    if name in ("jdbc-transactions", "ruoyi-startup", "gc-stress"):
        return "--only " + name
    return ""


def missing(name):
    if name in ("redis", "lettuce", "redisson", "boot-redis", "boot-nested-redis",
                "boot-nested-lettuce") and not shutil.which("redis-server"):
        return "redis-server"
    if name.startswith("jdbc"):
        return ", ".join(key for key in DB_KEYS if not os.getenv(key))
    if name == "https":
        for tool in ("openssl", "keytool"):
            if not shutil.which(tool):
                return tool
    if name in ("https", "crypto", "netty", "lettuce", "redisson", "platform") or name.startswith("boot"):
        if not (ROOT / "bin/lib/rt.jar").is_file():
            return "full Java 8 runtime (TOMATO_JAVA8_HOME)"
    if name == "ruoyi-startup" and not (ROOT / "ruoyi-admin.jar").is_file():
        return "ruoyi-admin.jar"
    return ""


def libraries(name, command, args, folder, skipped):
    """Use locally cached libraries when present, including the RuoYi Fastjson2 JAR."""
    if name == "fastjson":
        try:
            jar = dependency("com.alibaba.fastjson2:fastjson2:2.0.53", args.download)
            command.extend(["--fastjson", jar])
        except SystemExit:
            skipped.append("Fastjson2 2.0.53")
        if (ROOT / "ruoyi-admin.jar").is_file():
            command.extend(["--fastjson", ROOT / "ruoyi-admin.jar"])
        else:
            skipped.append("ruoyi-admin.jar")
        if "--fastjson" not in command:
            return "Fastjson2 JAR"
    if name in ("diff", "bench"):
        try:
            command.extend(["--gson", dependency("com.google.code.gson:gson:2.9.0", args.download)])
        except SystemExit:
            skipped.append("Gson 2.9.0")
    if name == "diff":
        local = ROOT / "target/spring-5.3.39"
        spring = folder / "spring"
        spring.mkdir()
        for part in SPRING:
            jar = local / f"spring-{part}-5.3.39.jar"
            if not jar.is_file():
                try:
                    jar = dependency(f"org.springframework:spring-{part}:5.3.39", args.download)
                except SystemExit:
                    skipped.append("Spring IoC 5.3.39")
                    return ""
            (spring / jar.name).symlink_to(jar)
        command.extend(["--spring", spring])
    return ""


def execute(name, command, log):
    env = os.environ.copy()
    if not name.startswith("jdbc"):
        for key in (*DB_KEYS, "VIEW_DB_URL"):
            env.pop(key, None)
    with log.open("w") as output:
        proc = subprocess.Popen(command, cwd=ROOT, env=env, stdin=subprocess.DEVNULL,
                                stdout=output, stderr=subprocess.STDOUT, start_new_session=True)
        timeout = 2100 if name == "gc-stress" else 1800
        try:
            return proc.wait(timeout=timeout)
        except (subprocess.TimeoutExpired, KeyboardInterrupt) as exc:
            # Terminate descendants too, including temporary Redis and web servers.
            os.killpg(proc.pid, signal.SIGKILL)
            proc.wait()
            if isinstance(exc, KeyboardInterrupt):
                raise
            print(f"Suite timed out after {timeout} seconds", file=output)
            return 124


def describe(name, lines, code):
    if code:
        failures = [line for line in lines if line.startswith(("FAIL ", "BASELINE "))]
        if name == "netty" and failures:
            failures = [" ".join(line.split()[:3]) for line in failures]
        return " | ".join(failures or lines[-2:]) or f"exit {code}"
    if name in ("rust", "rust-release"):
        passed = sum(int(m[1]) for line in lines if (m := re.match(r"test result: ok\. (\d+) passed", line)))
        return f"{passed} passed"
    memory_probes = ("MemoryModelProbe ", "InitializationProbe ", "SynchronizationProbe ",
                     "PublicationProbe ", "RacyAccessProbe ", "FinalizationProbe ")
    if name == "concurrent-gc":
        probes = ("FragmentationProbe ", "ConcurrentGcProbe ", "ReferenceProbe ",
                  "FullGcThreadTest ", "FullGcTest ", "GcRecoveryProbe ") + memory_probes
        runs = sum(" collections" in line or line.startswith(probes) for line in lines)
        return f"{runs} concurrent GC runs passed"
    if name == "bench-gc":
        return " | ".join(lines[-2:])
    if name == "concurrency":
        threads = sum(' collections' in line for line in lines)
        refs = sum(line.startswith("ReferenceProbe ") for line in lines)
        probes = sum(line.startswith(memory_probes) for line in lines)
        return f"{threads} thread-count / VM combinations, {refs} reference and {probes} memory model / initialization runs passed"
    if name.startswith("boot"):
        return f"{sum(line.startswith('tomato/test/') for line in lines)} checks passed across both VMs"
    if name == "jit":
        return next((line for line in lines if line.startswith("JitProbe passed")), lines[-1] if lines else "")
    if name in ("unsafe", "fastjson"):
        return f"{sum(line.startswith('PASS ') for line in lines)} VM runs passed"
    if name == "https":
        return " / ".join(line for line in lines if line.startswith("tomato "))
    return lines[-1] if lines else ""


def report(folder, results, excluded):
    counts = Counter(row["status"] for row in results)
    title = f"PASS {counts['PASS']}  FAIL {counts['FAIL']}  SKIP {counts['SKIP']}  (groups, including build)"
    data = {"counts": counts, "results": results, "disabled": excluded}
    (folder / "summary.json").write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")
    lines = ["# Tomato tests", "", title, "", "| Group | Result | Seconds | Details |", "|---|---|---:|---|"]
    for row in results:
        name = row["name"]
        label = f"[{name}]({name}.log)" if row["log"] else name
        detail = row["detail"].replace("|", "/")
        if row["skipped_optional"]:
            detail += " (skipped " + ", ".join(row["skipped_optional"]) + ")"
        lines.append(f"| {label} | {row['status']} | {row['seconds']:.2f} | {detail} |")
    if excluded:
        lines.extend(["", "Not selected: " + ", ".join(excluded)])
    (folder / "summary.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    print("\n" + title)
    print("Report:", folder / "summary.md")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--list", action="store_true", help="show groups without running them")
    parser.add_argument("--only", nargs="+", metavar="GROUP", help="run just the named groups")
    parser.add_argument("--tomato", type=Path, help="reuse a built executable and installed Java test JARs")
    parser.add_argument("--download", action="store_true", help="fetch missing framework dependencies")
    parser.add_argument("--bench", action="store_true", help="include performance benchmarks")
    parser.add_argument("--jdbc", action="store_true", help="include read-only JDBC with DB_* variables")
    parser.add_argument("--ruoyi-port", type=int, help="check an existing local RuoYi instance")
    args = parser.parse_args()
    if args.only and (args.bench or args.jdbc):
        parser.error("use group names with --only, e.g. --only jdbc bench")
    if args.ruoyi_port is not None and not 1 <= args.ruoyi_port <= 65535:
        parser.error("--ruoyi-port must be between 1 and 65535")
    plan = suites(args)
    if args.only:
        invalid = set(args.only) - plan.keys()
        if invalid:
            parser.error("unknown group(s): " + ", ".join(sorted(invalid)) + " (see --list)")
        plan = {name: plan[name] for name in args.only}
    if args.list:
        for name, command in plan.items():
            display = command[len(PYTHON):] if command[:len(PYTHON)] == PYTHON else command
            if "--tomato" in display:
                display = display[:1] + display[3:]
            print(f"{name:22} {disabled(name, args) or 'default':24} {' '.join(map(str, display))}")
        return 0

    REPORTS.mkdir(exist_ok=True, parents=True)
    folder = Path(tempfile.mkdtemp(prefix=datetime.now().strftime("%Y%m%d-%H%M%S-"), dir=REPORTS))
    print("Logs:", folder)
    results = []

    def run(name, cmd, reason=""):
        start = time.monotonic()
        log = folder / (name + ".log")
        code = None
        skipped = []
        try:
            reason = reason or missing(name) or libraries(name, cmd, args, folder, skipped)
            if reason:
                state, detail = "SKIP", reason
            else:
                print(f"RUN   {name}", flush=True)
                code = execute(name, cmd, log)
                lines = log.read_text(errors="replace").strip().splitlines()
                state = "PASS" if code == 0 else "FAIL"
                detail = lines[-1] if lines else ""
                if code and not args.download and detail.startswith("Missing ") and "use --download" in detail:
                    state = "SKIP"
                else:
                    detail = describe(name, lines, code)
        except (OSError, subprocess.CalledProcessError) as exc:
            state, detail = "FAIL", str(exc)
            log.write_text(detail + "\n")
        seconds = round(time.monotonic() - start, 2)
        print(f"{state:5} {name:22} {seconds:7.2f}s  {detail[:200]}")
        if skipped:
            print("      SKIP optional:", ", ".join(skipped))
        if state == "FAIL":
            print("      ", log)
        results.append(dict(name=name, status=state, seconds=seconds, exit_code=code,
                            detail=detail, skipped_optional=skipped, log=str(log) if log.exists() else None))
        return state == "PASS"

    build_ok = True
    if not args.tomato and any("--tomato" in cmd for cmd in plan.values()):
        build_ok = run("build", ["cargo", "build", "--locked", "--release", "--bin", "tomato",
                                 "--target-dir", "target"]) and run("java-build", ["./build.sh", "--java-only"])
    excluded = {}
    for name, cmd in plan.items():
        reason = disabled(name, args)
        if reason:
            excluded[name] = reason
            continue
        if "--tomato" in cmd and not build_ok:
            reason = "build failed"
        run(name, cmd, reason)

    failed = [row["name"] for row in results if row["status"] == "FAIL"]
    if excluded:
        print("Not selected:", ", ".join(excluded), "(see --list)")
    report(folder, results, excluded)
    if failed:
        print("Failed:", ", ".join(failed))
    required = set(args.only or [])
    if args.jdbc:
        required.add("jdbc")
    return int(bool(failed) or any(r["status"] == "SKIP" and r["name"] in required for r in results))


if __name__ == "__main__":
    raise SystemExit(main())
