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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "target/release/tomato")
    parser.add_argument("--rounds", type=int, default=3, help="benchmark samples, 0 to skip")
    parser.add_argument("--benchmark-only", action="store_true")
    args = parser.parse_args()
    vm = args.tomato.resolve(strict=True)
    with tempfile.TemporaryDirectory() as tmp:
        jar = build(tmp, "ConcurrentProbe")

        def run(*cmd):
            proc = subprocess.run(cmd, capture_output=True, text=True, timeout=60, cwd=ROOT)
            if proc.returncode or "panicked" in proc.stderr or "Exception in thread" in proc.stderr:
                raise RuntimeError(f"{cmd}\n{proc.stdout}\n{proc.stderr[-2000:]}")
            return proc.stdout.strip(), proc.stderr

        if not args.benchmark_only:
            refs = build(tmp, "ReferenceProbe")
            for case in ("references", "direct"):
                expected, _ = run("java", "-Xint", "-Xmx16m", "-XX:MaxDirectMemorySize=16m",
                                  "-jar", refs, case)
                for mode in ("-Xint", "-Xjit", "-Xjit-tiered"):
                    actual, log = run(vm, mode, "-Xmx16m", "-verbose:gc", "-jar", refs, case)
                    if not expected or expected != actual or "[Full GC #" not in log:
                        raise RuntimeError(f"{case} {mode}: {actual!r}, expected {expected!r}")
                    print(f"ReferenceProbe {case} {mode} passed", flush=True)

        for n in ("1", "2", "4", "8"):
            if not args.benchmark_only:
                expected, _ = run("java", "-jar", jar, n)
                for mode in ("-Xint", "-Xjit", "-Xjit-tiered"):
                    actual, log = run(vm, mode, "-Xjit-threshold=32", "-Xmx512k",
                                      "-verbose:gc", "-verbose:jit", "-jar", jar, n)
                    if actual != expected or not expected or "[Full GC #" not in log:
                        raise RuntimeError(f"{n} {mode}: {actual!r}, expected {expected!r}")
                    if mode == "-Xjit" and "executed method ConcurrentProbe$Worker.publish" not in log:
                        raise RuntimeError("Worker.publish did not enter the JIT")
                    print(f"{n} threads {mode}, {log.count('[Full GC #')} collections", flush=True)
                    print(actual, flush=True)
            if args.rounds:
                times = [int(run(vm, "-Xjit", "-Xjit-threshold=32", "-Xmx32m", "-jar", jar,
                                 n, "bench")[0]) for _ in range(args.rounds)]
                elapsed = statistics.median(times)
                print(f"{n} threads, {elapsed/1e6:.2f} ms, "
                      f"{int(n)*1600000*1e3/elapsed:.2f} M updates/s", flush=True)


if __name__ == "__main__":
    main()
