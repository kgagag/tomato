"""Compile once, compare interpreter/JIT with OpenJDK and time independent heap updates."""
from collections import deque
from pathlib import Path
import argparse
import statistics
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]


def build(directory, name):
    classes = Path(directory) / name
    classes.mkdir()
    jar = classes.with_suffix(".jar")
    source = Path(__file__).with_name(name + ".java").resolve()
    subprocess.run(["javac", "--release", "8", "-d", classes, source], check=True)
    subprocess.run(["jar", "cfe", jar, name, "-C", classes, "."], check=True)
    return jar


def measure_gc(vm, tmp, run, rounds):
    jar = build(tmp, "GcLatency")
    results = {"full": [], "concurrent": []}
    for i in range(rounds + 1):
        for gc in (list(results) if i % 2 == 0 else list(reversed(results))):
            out, log = run(vm, "-Xgc:" + gc, "-Xmx32m", "-Xjit-tiered",
                           "-Xjit-threshold=32", "-verbose:gc", "-jar", jar)
            elapsed, count, gap = map(int, out.split())
            if log.count(f"[{gc.title()} GC #") != 21 or log.count(" GC #") != 21:
                raise RuntimeError(f"Unexpected GC count: {log[-1000:]}")
            if i:
                results[gc].append((elapsed / 1e6, count * 1000 / elapsed, gap / 1e6))
    for mode, samples in results.items():
        elapsed, rate, gap = map(statistics.median, zip(*samples))
        print(f"{mode}: {rounds} runs, 20 collections in {elapsed:.3f} ms, "
              f"{rate:.3f} M samples/s, median max gap {gap:.3f} ms")


def check_stress(output, log, seconds):
    previous = [0] * 8
    elapsed = 0
    lines = output.splitlines()
    for line in lines:
        if line.startswith("progress "):
            elapsed, used, *counts = map(int, line.split()[1:])
            if not 0 < used <= 8 * 1024 * 1024:
                raise RuntimeError(f"Invalid heap usage: {line}")
            if len(counts) != 8 or any(n <= old for n, old in zip(counts, previous)):
                raise RuntimeError(f"Worker stalled: {previous} -> {line}")
            previous = counts
    if elapsed < seconds * 1000 or lines[-1] != "tomato/test/GcStress passed":
        raise RuntimeError(f"Incomplete stress run: {output[-500:]}")
    graphs, total, retained, remaining = lines[-2].split()
    if (graphs != "graphs" or int(total) < sum(previous)
            or retained != "retainedBytes" or not 0 < int(remaining) <= 8 * 1024 * 1024):
        raise RuntimeError(f"Invalid final counts: {lines[-2]}")

    collections = 0
    compiled = False
    for line in log:
        if "[Full GC #" in line or "panicked" in line or "Exception in thread" in line:
            raise RuntimeError(line)
        if "[Concurrent GC #" in line:
            collections += 1
        if "executed method GcStress$Worker.step" in line:
            compiled = True
    # The last two collections are explicitly requested after the workers join.
    if collections <= 2 or not compiled:
        raise RuntimeError(f"Expected concurrent collection and JIT execution: {collections=}, {compiled=}")
    print(f"GcStress passed, {elapsed / 1000:.1f}s, 8 workers, {collections} collections, "
          f"{total} graphs, {remaining} bytes retained")


def stress_gc(vm, tmp, seconds):
    jar = build(tmp, "GcStress")
    cmd = [vm, "-Xgc:concurrent", "-Xmx8m", "-Xjit-tiered", "-Xjit-threshold=32",
           "-verbose:gc", "-verbose:jit", "-jar", jar, str(seconds)]
    print(f"Running GcStress for {seconds}s", flush=True)
    # Verbose allocation logs can reach hundreds of MiB. Read them one line at a time.
    with tempfile.TemporaryFile(mode="w+") as log:
        result = subprocess.run(cmd, cwd=ROOT, stdout=subprocess.PIPE, stderr=log,
                                text=True, timeout=seconds + 60)
        print(result.stdout, end="")
        log.seek(0)
        if result.returncode:
            print("".join(deque(log, maxlen=30)))
            result.check_returncode()
        check_stress(result.stdout, log, seconds)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "target/release/tomato")
    parser.add_argument("--rounds", type=int, default=3, help="benchmark samples, 0 to skip")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--benchmark-only", action="store_true")
    modes.add_argument("--concurrent-gc", action="store_true")
    modes.add_argument("--stress-gc", type=int, metavar="SECONDS",
                       help="run concurrent GC checks, repeated heap exhaustion and a timed stress test")
    modes.add_argument("--benchmark-gc", action="store_true")
    args = parser.parse_args()
    if args.stress_gc is not None:
        if args.stress_gc < 2:
            parser.error("--stress-gc requires at least 2 seconds")
        args.concurrent_gc = True
    vm = args.tomato.resolve(strict=True)
    with tempfile.TemporaryDirectory() as tmp:
        def run(*cmd):
            proc = subprocess.run(cmd, capture_output=True, text=True, timeout=60, cwd=ROOT)
            if proc.returncode or "panicked" in proc.stderr or "Exception in thread" in proc.stderr:
                raise RuntimeError(f"{cmd}\n{proc.stdout}\n{proc.stderr[-2000:]}")
            return proc.stdout.strip(), proc.stderr

        if args.benchmark_gc:
            if args.rounds <= 0:
                parser.error("--benchmark-gc requires positive --rounds")
            return measure_gc(vm, tmp, run, args.rounds)

        jar = build(tmp, "ConcurrentProbe")
        label = "[Concurrent GC #" if args.concurrent_gc else "[Full GC #"

        def run_gc(*options):
            flags = ["-Xgc:concurrent"] if args.concurrent_gc else []
            actual, log = run(vm, *flags, *options)
            if label not in log or (args.concurrent_gc and "[Full GC #" in log):
                raise RuntimeError(f"Unexpected collector for {options}: {log[-1000:]}")
            return actual, log

        if args.concurrent_gc:
            fragmented = build(tmp, "FragmentationProbe")
            graph = build(tmp, "ConcurrentGcProbe")
            expected, _ = run("java", "-jar", graph)
            for mode in ("-Xint", "-Xjit", "-Xjit-tiered"):
                flags = (mode, "-Xjit-threshold=32", "-verbose:gc")
                actual, log = run_gc(*flags, "-Xmx2m", "-jar", fragmented)
                if (actual != "tomato/test/FragmentationProbe passed"
                        or "[Concurrent allocation] bytes=921608, segments=" not in log):
                    raise RuntimeError(f"fragmented array {mode}: {actual!r}\n{log[-1000:]}")
                print(f"FragmentationProbe {mode} passed", flush=True)
                actual, _ = run_gc(*flags, "-Xmx512k", "-jar", graph)
                if not expected or actual != expected:
                    raise RuntimeError(f"graph transfer {mode}: {actual!r}, expected {expected!r}")
                print(f"ConcurrentGcProbe {mode} passed", flush=True)
                for case, count in (("FullGcThreadTest", 2), ("FullGcTest", 5)):
                    actual, _ = run_gc(*flags, "-Xmx256k", "tomato/test/" + case)
                    if actual.splitlines() != [f"tomato/test/{case} passed"] * count:
                        raise RuntimeError(f"{case} {mode}: {actual!r}")
                    print(f"{case} {mode} passed", flush=True)

        if not args.benchmark_only:
            for name in ("MemoryModelProbe", "InitializationProbe", "SynchronizationProbe",
                         "PublicationProbe", "RacyAccessProbe", "FinalizationProbe"):
                probe = build(tmp, name)
                expected, _ = run("java", "-jar", probe)
                for mode in ("-Xint", "-Xjit", "-Xjit-tiered"):
                    # Compile the short helpers before the handshakes finish.
                    sync = ["-Xjit-sync"] if mode == "-Xjit-tiered" else []
                    actual, log = run_gc(mode, *sync, "-Xjit-threshold=16", "-Xmx4m",
                                         "-verbose:gc", "-verbose:jit", "-jar", probe)
                    if not expected or actual != expected:
                        raise RuntimeError(f"{name} {mode}: {actual!r}, expected {expected!r}")
                    if name == "PublicationProbe" and mode != "-Xint":
                        if not any("executed method PublicationProbe$Holder.publish(" in line
                                   and "exit=return" in line for line in log.splitlines()):
                            raise RuntimeError(f"{mode}: publication did not complete in the JIT")
                    if name == "MemoryModelProbe" and mode != "-Xint":
                        helpers = ["Mailbox.publish", "Cell.left", "Cell.right", "Counter.increment"]
                        for helper in helpers:
                            if f"executed method {name}${helper}(" not in log:
                                raise RuntimeError(f"{mode}: {helper} did not enter the JIT")
                        if mode == "-Xjit-tiered" and not any(
                                "executed method MemoryModelProbe.signal(" in line and "exit=return" in line
                                for line in log.splitlines()):
                            raise RuntimeError("Tiered JIT did not complete the volatile static write")
                    print(f"{name} {mode} passed", flush=True)
                    print(actual, flush=True)

            refs = build(tmp, "ReferenceProbe")
            for case in ("references", "direct"):
                expected, _ = run("java", "-Xint", "-Xmx16m", "-XX:MaxDirectMemorySize=16m",
                                  "-jar", refs, case)
                for mode in ("-Xint", "-Xjit", "-Xjit-tiered"):
                    actual, _ = run_gc(mode, "-Xmx16m", "-verbose:gc", "-jar", refs, case)
                    if not expected or expected != actual:
                        raise RuntimeError(f"{case} {mode}: {actual!r}, expected {expected!r}")
                    print(f"ReferenceProbe {case} {mode} passed", flush=True)

        for n in ("1", "2", "4", "8"):
            if not args.benchmark_only:
                expected, _ = run("java", "-jar", jar, n)
                for mode in ("-Xint", "-Xjit", "-Xjit-tiered"):
                    actual, log = run_gc(mode, "-Xjit-threshold=32", "-Xmx512k",
                                         "-verbose:gc", "-verbose:jit", "-jar", jar, n)
                    if actual != expected or not expected:
                        raise RuntimeError(f"{n} {mode}: {actual!r}, expected {expected!r}")
                    if mode == "-Xjit" and "executed method ConcurrentProbe$Worker.publish" not in log:
                        raise RuntimeError("Worker.publish did not enter the JIT")
                    print(f"{n} threads {mode}, {log.count(label)} collections", flush=True)
                    print(actual, flush=True)
            if args.rounds and not args.concurrent_gc:
                times = [int(run(vm, "-Xjit", "-Xjit-threshold=32", "-Xmx32m", "-jar", jar,
                                 n, "bench")[0]) for _ in range(args.rounds)]
                elapsed = statistics.median(times)
                print(f"{n} threads, {elapsed/1e6:.2f} ms, "
                      f"{int(n)*1600000*1e3/elapsed:.2f} M updates/s", flush=True)

        if args.concurrent_gc:
            recovery = build(tmp, "GcRecoveryProbe")
            for mode in ("-Xint", "-Xjit", "-Xjit-tiered"):
                actual, _ = run_gc(mode, "-Xmx1m", "-Xjit-threshold=32", "-verbose:gc",
                                   "-jar", recovery)
                if actual != "tomato/test/GcRecoveryProbe passed":
                    raise RuntimeError(f"heap recovery {mode}: {actual!r}")
                print(f"GcRecoveryProbe {mode} passed", flush=True)

        if args.stress_gc:
            stress_gc(vm, tmp, args.stress_gc)


if __name__ == "__main__":
    main()
