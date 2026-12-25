"""Compile once, compare interpreter/JIT with OpenJDK and time independent heap updates."""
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "target/release/tomato")
    parser.add_argument("--rounds", type=int, default=3, help="benchmark samples, 0 to skip")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--benchmark-only", action="store_true")
    modes.add_argument("--concurrent-gc", action="store_true")
    modes.add_argument("--benchmark-gc", action="store_true")
    args = parser.parse_args()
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


if __name__ == "__main__":
    main()
