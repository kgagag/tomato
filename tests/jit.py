"""Compare Java 8 results and require actual compiled entries, including one-shot OSR."""
import argparse
import difflib
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "tests/jit/JitProbe.java"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "bin/tomato")
    vm = parser.parse_args().tomato.resolve()
    with tempfile.TemporaryDirectory() as temp:
        jar = Path(temp) / "probe.jar"
        subprocess.run(["javac", "--release", "8", "-encoding", "UTF-8", "-d", temp, SOURCE,
                        SOURCE.with_name("LibraryProbe.java"), SOURCE.with_name("GenericProbe.java"),
                        SOURCE.with_name("CacheProbe.java"), SOURCE.with_name("HeapProbe.java")], check=True)
        classes = sorted(p.name for p in Path(temp).glob("*.class"))
        subprocess.run(["jar", "cfe", jar, "JitProbe", *classes], cwd=temp, check=True)

        def run(*args):
            result = subprocess.run([*args, "-jar", jar], cwd=ROOT, timeout=90,
                                    capture_output=True, text=True)
            if result.returncode:
                raise SystemExit(result.stderr)
            return result

        expected = run("java", "-Xint").stdout
        interp = run(vm, "-Xjit", "-Xint", "-verbose:jit", "-Xmx2m")
        jit = run(vm, "-Xjit", "-Xjit-threshold=2", "-verbose:jit", "-verbose:gc", "-Xmx2m")
        for name, result in [("interpreter", interp), ("JIT", jit)]:
            if not expected or result.stdout != expected:
                raise SystemExit("".join(difflib.unified_diff(
                    expected.splitlines(True), result.stdout.splitlines(True), "OpenJDK", name)))
        if "[jit]" in interp.stderr:
            raise SystemExit("-Xint did not disable the JIT")
        if "[Full GC #" not in jit.stderr:
            raise SystemExit("Expected a Full GC with the small test heap")
        hits = re.findall(r"\[jit\] executed (method|loop) JitProbe\.(\w+)\(", jit.stderr)
        for name in ("step fold nested dense sparse shifts wide divide copy bytes arrays "
                     "floating casts choose").split():
            if hits.count(("method", name)) != 1:
                raise SystemExit(f"Expected a single compiled entry for {name}, saw {hits}")
        if ("loop", "once") not in hits or any(
                ("method", m) in hits for m in ("once", "locked", "caught", "main")):
            raise SystemExit(f"Unexpected loop or fallback behavior: {hits}")
        library = re.findall(r"\[jit\] executed method LibraryProbe\.(\w+)\(", jit.stderr)
        for name in ("sum", "lookup", "append", "scan", "unit"):
            if library.count(name) != 1:
                raise SystemExit(f"Expected compiled LibraryProbe.{name}, saw {library}")
        generic = re.findall(r"\[jit\] executed method GenericProbe\.(\w+)\(.* exit=return", jit.stderr)
        for name in ("transform", "query", "emit", "transfer", "bits"):
            if generic.count(name) != 1:
                raise SystemExit(f"Expected compiled return for GenericProbe.{name}, saw {generic}")
        heap = re.findall(r"\[jit\] executed method HeapProbe\.(\w+)\(.* exit=return", jit.stderr)
        for name in ("fields", "nested", "copyAndRead"):
            if heap.count(name) != 1:
                raise SystemExit(f"Expected compiled return for HeapProbe.{name}, saw {heap}")
        print(f"JitProbe passed, {len(expected.splitlines())} outputs matched, "
              f"{len(hits) + len(library) + len(generic) + len(heap)} compiled entries executed")

        subprocess.run(["jar", "cfe", jar, "CacheProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint")
        small = run(vm, "-Xjit", "-Xjit-threshold=2", "-Xjit-cache-entries=2", "-verbose:jit")
        if small.stdout != expected.stdout:
            raise SystemExit(f"CacheProbe output mismatch: {small.stdout!r}")
        hits = re.findall(r"\[jit\] executed (method|loop) CacheProbe\.(\w+)\(", small.stderr)
        methods = [name for kind, name in hits if kind == "method"]
        if methods[:4] != ["hot", "cold", "late", "cold"] or hits.count(("loop", "loop")) != 2:
            raise SystemExit(f"Unexpected cache replacements: {hits}")
        print("CacheProbe passed, hot method kept, evicted method and loop recompiled")


if __name__ == "__main__":
    main()
